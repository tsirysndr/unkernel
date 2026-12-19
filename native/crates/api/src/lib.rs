// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod bsdkrun;
mod events;
mod herder;
mod monitor;
mod names;
mod relocation;
mod ssh;
mod store;
mod terminals;
mod worker;
mod volumes;
pub use worker::Worker;

/// Check the worker's guest profile exclusions before allocating guest resources.
pub fn check_guest_enabled(guest: &str) -> std::result::Result<(), String> {
    if std::env::var("UNKERNEL_DISABLED_GUESTS")
        .unwrap_or_default()
        .split(',')
        .any(|name| name.trim().eq_ignore_ascii_case(guest))
    {
        return Err(format!("{guest} is disabled on this worker"));
    }
    Ok(())
}

/// Distributions backed by a read-only Linux image and a private overlay disk.
pub const LINUX_DISTROS: &[&str] = &[
    "alpine",
    "debian",
    "nixos",
    "ubuntu",
    "fedora",
    "alma",
    "rocky",
    "arch",
    "gentoo",
    "opensuse",
    "slackware",
    "codex",
    "claude",
    "opencode",
    "kiro",
    "hermes",
    "openclaw",
];

use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use store::{Status, Store, Validator};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;

#[derive(clap::Args)]
pub struct Options {
    /// Serve gateway sandboxes through bsdkrun using a dedicated database.
    #[arg(long, requires = "database")]
    bsdkrun: bool,
    /// Coordinator dashboard URL to show in the machine dashboard sidebar.
    #[arg(long)]
    cluster_dashboard: Option<url::Url>,
    /// Override the gateway CPU default for new SSH guests on this worker.
    #[arg(long, env = "UNKERNEL_GUEST_CPUS", value_parser = clap::value_parser!(u32).range(1..=256))]
    ssh_guest_cpus: Option<u32>,
    /// Allow SSH guests to share host CPUs beyond the physical reservation budget.
    #[arg(long)]
    ssh_cpu_overcommit: bool,
    /// HTTP listen address.
    #[arg(long, default_value = "127.0.0.1:7781")]
    listen: SocketAddr,
    /// Bearer token (also read from UNKERNEL_API_TOKEN). Generated when omitted.
    #[arg(long)]
    token: Option<String>,
    /// SQLite machine database (defaults to $XDG_STATE_HOME/unkernel/machines.sqlite3).
    #[arg(long)]
    database: Option<PathBuf>,
}

#[derive(Clone, Serialize)]
pub struct GuestMetadata {
    pub os: Option<&'static str>,
    pub distro: Option<String>,
    pub cpus: u32,
    pub memory_mib: Option<u32>,
    pub disks: Vec<DiskMetadata>,
}

#[derive(Clone, Serialize)]
pub struct DiskMetadata {
    pub name: String,
    pub bytes: Option<u64>,
}

type Describe = fn(Vec<String>, &std::path::Path) -> Option<GuestMetadata>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Spec {
    #[serde(default = "boot")]
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    options: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    cwd: Option<PathBuf>,
}
fn boot() -> String {
    "boot".into()
}
impl Spec {
    fn resolve(mut self, validate: Validator) -> Result<Self, Error> {
        let mut args = Vec::new();
        for (name, value) in std::mem::take(&mut self.options) {
            if name.is_empty()
                || name.starts_with('-')
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            {
                return Err(Error::bad(
                    "expected a CLI long option name without leading dashes",
                ));
            }
            let values = match value {
                serde_json::Value::Array(values) => values,
                value => vec![value],
            };
            for value in values {
                use serde_json::Value;
                match value {
                    Value::Bool(true) => args.push(format!("--{name}")),
                    Value::String(s) => args.push(format!("--{name}={s}")),
                    Value::Number(n) => args.push(format!("--{name}={n}")),
                    _ => {
                        return Err(Error::bad(
                            "use true for a switch, a string or number for a value, or an array to repeat an option",
                        ));
                    }
                }
            }
        }
        args.append(&mut self.args);
        self.args = args;
        self.validate(validate)?;
        let cwd = self
            .cwd
            .as_deref()
            .unwrap_or(std::path::Path::new("."))
            .canonicalize()
            .map_err(|e| Error::bad(format!("invalid working directory: {e}")))?;
        if !cwd.is_dir() {
            return Err(Error::bad("expected a working directory"));
        }
        self.cwd = Some(cwd);
        Ok(self)
    }
    fn argv(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.command.as_str()).chain(self.args.iter().map(String::as_str))
    }
    fn metadata(&self, describe: Describe) -> Option<GuestMetadata> {
        describe(
            std::iter::once("unkernel")
                .chain(self.argv())
                .map(str::to_owned)
                .collect(),
            self.cwd.as_deref().unwrap_or(std::path::Path::new(".")),
        )
    }
    fn validate(&self, validate: Validator) -> Result<Option<PathBuf>, Error> {
        if !matches!(
            self.command.as_str(),
            "boot" | "run" | "prepare" | "precompile" | "exec" | "fetch"
        ) {
            return Err(Error::bad("unsupported CLI command"));
        }
        if self.args.iter().any(|s| s.contains('\0')) {
            return Err(Error::bad("arguments cannot contain NUL"));
        }
        validate(
            std::iter::once("unkernel")
                .chain(self.argv())
                .map(str::to_owned)
                .collect(),
        )
        .map_err(Error::bad)
    }
}

pub(crate) struct Error(StatusCode, String);
impl Error {
    fn bad(s: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, s.into())
    }
    fn conflict(s: impl Into<String>) -> Self {
        Self(StatusCode::CONFLICT, s.into())
    }
    fn missing() -> Self {
        Self(StatusCode::NOT_FOUND, "unknown machine".into())
    }
}
impl From<anyhow::Error> for Error {
    fn from(error: anyhow::Error) -> Self {
        eprintln!("machine API: {error:#}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "machine operation failed".into(),
        )
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({"error":self.1}))).into_response()
    }
}

type App = Arc<Mutex<Store>>;
async fn auth(State(key): State<[u8; 32]>, request: Request, next: Next) -> Response {
    let allowed = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .is_some_and(|(scheme, token)| {
            scheme.eq_ignore_ascii_case("bearer")
                && bool::from(key.ct_eq(&Sha256::digest(token.as_bytes())))
        })
        || terminals::authorized(&request, &key);
    if allowed {
        if request.method() == axum::http::Method::GET {
            return next.run(request).await;
        }
        // A client disconnect must not cancel an accepted mutation between
        // its SQLite write and its matching process transition.
        return tokio::spawn(next.run(request))
            .await
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    }
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
    )
        .into_response()
}
async fn list(State(state): State<App>) -> Json<Vec<Status>> {
    Json(
        state
            .lock()
            .await
            .machines
            .values()
            .map(|m| m.status())
            .collect(),
    )
}
async fn create(
    State(state): State<App>,
    Json(spec): Json<Spec>,
) -> Result<impl IntoResponse, Error> {
    let mut store = state.lock().await;
    if store.bsdkrun { return Err(Error::bad("use the SSH sandbox API on this worker")); }
    Ok((
        StatusCode::CREATED,
        Json(store.create(spec, None, None).await?),
    ))
}
async fn branch(
    State(state): State<App>,
    Path(selector): Path<String>,
    body: Bytes,
) -> Result<impl IntoResponse, Error> {
    if !body.is_empty() {
        return Err(Error::bad("branch takes an empty body"));
    }
    let (id, parent_id, socket, mut spec, dir) = {
        let store = state.lock().await;
        store.available()?;
        let id = store.resolve(&selector)?;
        let m = store.machines.get(&id).ok_or_else(Error::missing)?;
        if m.ssh_account {
            return Err(Error::conflict("branch this sandbox through its SSH workspace"));
        }
        let source = m.branch_source().ok_or_else(|| Error::conflict("branch requires a running branchable guest or a new machine with its branch checkpoint"))?;
        let dir = tempfile::Builder::new()
            .prefix("branch-")
            .tempdir_in(&store.locks)
            .map_err(anyhow::Error::from)?;
        let socket = match source {
            store::BranchSource::Live(socket) => Some(socket),
            store::BranchSource::Checkpoint(checkpoint) => {
                // Acquire our own link while deletion of the source is locked out.
                std::fs::hard_link(checkpoint, dir.path().join("state.kw"))
                    .map_err(anyhow::Error::from)?;
                None
            }
        };
        (id, m.status.id.clone(), socket, m.spec.clone(), dir)
    };
    let file = dir.path().join("state.kw");
    if let Some(socket) = socket {
        tokio::time::timeout(
            Duration::from_secs(180),
            unkernel_client::branch::capture(&socket, &file),
        )
        .await
        .map_err(|_| Error::conflict("timed out waiting for a checkpoint"))?
        .map_err(|e| Error::conflict(format!("{e:#}")))?;
    }
    let path = file
        .to_str()
        .ok_or_else(|| Error::bad("checkpoint path must be UTF-8"))?;
    // A restored guest resumes the captured input queue. Do not replay the
    // parent's launch script or reuse its one-shot checkpoint destination.
    let mut args = vec![format!("--restore={path}")];
    let mut source = spec.args.into_iter();
    while let Some(arg) = source.next() {
        if arg == "--" {
            args.push(arg);
            args.extend(source);
            break;
        }
        let (name, value) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if matches!(name, "--restore" | "--save" | "--input" | "--input-delay") {
            if value.is_none() {
                source.next();
            }
        } else {
            args.push(arg);
        }
    }
    spec.args = args;
    let status = state
        .lock()
        .await
        .create(spec, Some((parent_id, id, path)), None)
        .await?;
    let _ = dir.keep();
    Ok((StatusCode::CREATED, Json(status)))
}

async fn inspect(
    State(state): State<App>,
    Path(selector): Path<String>,
) -> Result<Json<Status>, Error> {
    let state = state.lock().await;
    let id = state.resolve(&selector)?;
    Ok(Json(
        state.machines.get(&id).ok_or_else(Error::missing)?.status(),
    ))
}
async fn replace(
    State(state): State<App>,
    Path(selector): Path<String>,
    Json(spec): Json<Spec>,
) -> Result<Json<Status>, Error> {
    let mut state = state.lock().await;
    let id = state.resolve(&selector)?;
    state.available()?;
    relocation::editable(&state.db, id).await?;
    if state.bsdkrun { return Err(Error::bad("bsdkrun sandbox profiles cannot be replaced")); }
    let spec = spec.resolve(state.validate)?;
    let Store {
        db,
        machines,
        describe,
        ..
    } = &mut *state;
    let m = machines.get_mut(&id).ok_or_else(Error::missing)?;
    if m.live.is_some() {
        return Err(Error::conflict("stop the machine before editing it"));
    }
    sqlx::query("UPDATE machines SET spec=?,state='created',exit_code=NULL WHERE id=?")
        .bind(serde_json::to_string(&spec).map_err(anyhow::Error::from)?)
        .bind(id)
        .execute(&*db)
        .await
        .map_err(anyhow::Error::from)?;
    m.status.metadata = spec.metadata(*describe);
    m.status.command = spec.command.clone();
    m.status.state = "created".into();
    m.status.exit_code = None;
    m.spec = spec;
    Ok(Json(m.status()))
}
fn unlink_branch_file(path: &std::path::Path) -> anyhow::Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("remove branch file {}", path.display())),
    }
}

async fn remove(
    State(state): State<App>,
    Path(selector): Path<String>,
) -> Result<StatusCode, Error> {
    let mut state = state.lock().await;
    let id = state.resolve(&selector)?;
    state.available()?;
    let m = state.machines.get(&id).ok_or_else(Error::missing)?;
    if m.live.is_some() {
        return Err(Error::conflict("stop the machine before deleting it"));
    }
    relocation::editable(&state.db, id).await?;
    let checkpoint: Option<String> =
        sqlx::query_scalar("SELECT checkpoint FROM branches WHERE machine_id=?")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(anyhow::Error::from)?;
    let _vm_lock = if state.bsdkrun && m.ssh_account {
        let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true)
            .open(state.locks.join(id.to_string())).map_err(anyhow::Error::from)?;
        file.try_lock().map_err(|_| Error::conflict("sandbox disk is busy"))?;
        Some(file)
    } else { None };
    if state.bsdkrun && m.ssh_account && volumes::enabled() {
        volumes::call("retire",&serde_json::json!({"instance":m.status.id})).await?;
    }
    let branch_account = if checkpoint.is_some() && m.ssh_account {
        let (owner, guest): (String, String) = sqlx::query_as(
            "SELECT fingerprint,guest FROM ssh_accounts WHERE machine_id=?",
        ).bind(id).fetch_one(&state.db).await.map_err(anyhow::Error::from)?;
        Some((owner, guest))
    } else { None };
    let mut tx = state.db.begin().await.map_err(anyhow::Error::from)?;
    if let Some((owner, guest)) = &branch_account {
        // Keep the account discoverable for a retry if storage cleanup fails.
        if state.bsdkrun {
            bsdkrun::remove_branch_disks(&state.locks.join("bsdkrun"), owner).await?;
        } else {
            let checkpoint = std::path::Path::new(checkpoint.as_ref().unwrap());
            unlink_branch_file(&checkpoint.with_extension("disk"))?;
            unlink_branch_file(checkpoint)?;
            unlink_branch_file(&ssh::private_disk(&state.locks, owner, guest))?;
        }
        sqlx::query("DELETE FROM ssh_accounts WHERE machine_id=?").bind(id).execute(&mut *tx).await.map_err(anyhow::Error::from)?;
    }
    sqlx::query("DELETE FROM machines WHERE id=?")
        .bind(id).execute(&mut *tx).await.map_err(anyhow::Error::from)?;
    tx.commit().await.map_err(anyhow::Error::from)?;
    state.machines.remove(&id);
    if let Some(checkpoint) = checkpoint {
        let checkpoint = PathBuf::from(checkpoint);
        if let Err(error) = std::fs::remove_file(&checkpoint) && error.kind() != std::io::ErrorKind::NotFound {
            eprintln!("remove branch checkpoint: {error}");
        }
        if let Some(dir) = checkpoint.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
    // SQLite AUTOINCREMENT keeps a deleted worker ID from being reused.
    if let Err(error) = std::fs::remove_file(state.locks.join(id.to_string()))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("remove machine {id} worker lock: {error}");
    }
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize, Default)]
struct LogCursor {
    #[serde(default)]
    follow: bool,
    offset: Option<u64>,
    run: Option<String>,
}
async fn logs(
    State(state): State<App>,
    Path(selector): Path<String>,
    Query(cursor): Query<LogCursor>,
) -> Result<Response, Error> {
    let id = state.lock().await.resolve(&selector)?;
    let run = cursor.run.as_deref().and_then(|s| s.parse::<u64>().ok());
    if cursor.follow {
        let waiting = {
            let store = state.lock().await;
            let machine = store.machines.get(&id).ok_or_else(Error::missing)?;
            // Subscribe before inspecting the cursor so an arriving write cannot
            // slip between the snapshot and the wait. The sender spans restarts.
            let changed = machine.log_changed.subscribe();
            let log = machine.log.lock().unwrap();
            (run == Some(log.run) && cursor.offset == Some(log.end)).then_some(changed)
        };
        if let Some(mut changed) = waiting {
            let _ = tokio::time::timeout(Duration::from_secs(20), changed.changed()).await;
        }
    }
    let state = state.lock().await;
    let machine = state.machines.get(&id).ok_or_else(Error::missing)?;
    let log = machine.log.lock().unwrap();
    let (start, bytes) = log.read_since(run, cursor.offset);
    Ok((
        [
            ("x-log-run", log.run.to_string()),
            ("x-log-offset", start.to_string()),
        ],
        bytes,
    )
        .into_response())
}
async fn config(
    State(state): State<App>,
    Path(selector): Path<String>,
) -> Result<Json<serde_json::Value>, Error> {
    let state = state.lock().await;
    let id = state.resolve(&selector)?;
    Ok(Json(
        serde_json::to_value(&state.machines.get(&id).ok_or_else(Error::missing)?.spec)
            .map_err(anyhow::Error::from)?,
    ))
}
async fn action(
    State(state): State<App>,
    Path((selector, action)): Path<(String, String)>,
    body: Bytes,
) -> Result<Json<Status>, Error> {
    let mut state = state.lock().await;
    let id = state.resolve(&selector)?;
    state.available()?;
    let Store {
        db,
        locks,
        machines,
        validate,
        ..
    } = &mut *state;
    let m = machines.get_mut(&id).ok_or_else(Error::missing)?;
    m.refresh(db, locks).await?;
    if action != "stdin" && !body.is_empty() {
        return Err(Error::bad("action takes an empty body"));
    }
    if action == "start" || (action == "restart" && m.live.is_none()) {
        m.start(db, locks).await?;
        return Ok(Json(m.status()));
    }
    let op = match action.as_str() {
        "pause" => b'p',
        "resume" => b'r',
        "stop" | "restart" => b's',
        "checkpoint" => b'c',
        "stdin" => b'i',
        "eof" => b'e',
        _ => {
            return Err(Error(
                StatusCode::NOT_FOUND,
                "unknown machine action".into(),
            ));
        }
    };
    let live = m
        .live
        .as_ref()
        .ok_or_else(|| Error::conflict("machine is inactive"))?;
    if m.status.state == "stopping"
        || action == "pause" && m.status.state == "paused"
        || action == "resume" && m.status.state != "paused"
    {
        return Err(Error::conflict("operation conflicts with machine state"));
    }
    if action == "checkpoint" {
        let path = m
            .spec
            .validate(*validate)?
            .ok_or_else(|| Error::conflict("start with --save to enable checkpoints"))?;
        if m.status.state == "paused"
            || m.spec
                .cwd
                .as_deref()
                .unwrap_or(std::path::Path::new("."))
                .join(path)
                .exists()
        {
            return Err(Error::conflict(
                "checkpoint needs a running machine and a new destination",
            ));
        }
    }
    worker::request(&live.control, op, body.to_vec())
        .await
        .map_err(|e| Error::conflict(e.to_string()))?;
    if matches!(action.as_str(), "stdin" | "resume") {
        live.access.touch();
    }
    let new_state = match action.as_str() {
        "pause" => Some("paused"),
        "resume" => Some("running"),
        "stop" | "restart" => Some("stopping"),
        _ => None,
    };
    if let Some(s) = new_state {
        m.restart = action == "restart";
        m.record(db, s, None).await?
    }
    Ok(Json(m.status()))
}

pub async fn serve(options: Options, validate: Validator, describe: Describe) -> Result<()> {
    let token = options.token.or(std::env::var("UNKERNEL_API_TOKEN").ok());
    let generated = token.is_none();
    let token = match token {
        Some(t) => t,
        None => {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes)?;
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        }
    };
    ensure!(
        !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()),
        "API token must contain visible ASCII characters without spaces"
    );
    let db = match options.database {
        Some(path) => path,
        None => std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|v| PathBuf::from(v).join(".local/state")))
            .context("set --database or XDG_STATE_HOME")?
            .join("unkernel/machines.sqlite3"),
    };
    let (validate, describe) = if options.bsdkrun {
        bsdkrun::probe().await?;
        (bsdkrun::validate as Validator, bsdkrun::describe as Describe)
    } else { (validate, describe) };
    let state = Arc::new(Mutex::new(
        Store::open(
            &db,
            validate,
            describe,
            options.ssh_cpu_overcommit,
            options.ssh_guest_cpus,
            options.bsdkrun,
        )
        .await?,
    ));
    let key: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let dashboard = options
        .cluster_dashboard
        .map(|url| -> Result<_> {
            ensure!(
                matches!(url.scheme(), "http" | "https")
                    && url.host().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "expected an HTTP(S) dashboard URL"
            );
            Ok(url.to_string())
        })
        .transpose()?;
    let (inventory, _) = tokio::sync::watch::channel::<Option<Arc<String>>>(None);
    let app = Router::new()
        .route("/v1/events", get(events::open))
        .layer(axum::Extension(inventory.clone()))
        .route(
            "/v1/cluster-dashboard",
            get(move || async move { Json(dashboard) }),
        )
        .route(
            "/v1/ssh-relocations/{key}/{id}/{op}",
            post(relocation::handle).layer(DefaultBodyLimit::max(12 * 1024 * 1024)),
        )
        .route("/v1/workspace-disks/control", post(volumes::control).layer(DefaultBodyLimit::max(4096)))
        .route("/v1/workspace-disks", post(volumes::manage).layer(DefaultBodyLimit::max(512*1024)))
        .route("/v1/ssh-node/resources", get(ssh::resources))
        .route("/v1/ssh-node", get(ssh::inventory).post(ssh::admission))
        .route("/v1/ssh-machines/{key}", get(ssh::usage).put(ssh::connect))
        .route("/v1/machines", get(list).post(create))
        .route(
            "/v1/machines/{id}",
            get(inspect).put(replace).delete(remove),
        )
        .route("/v1/machines/{id}/herder", post(herder::setup))
        .route("/v1/machines/{id}/herdr", get(terminals::herdr))
        .route("/v1/machines/{id}/terminals", get(terminals::open))
        .route("/v1/machines/{id}/tcp/{port}", get(terminals::tcp))
        .route("/v1/machines/{id}/rex/{operation}", get(terminals::rex))
        .route("/v1/ssh-machines/{owner}/instances/{instance}/branches/{child}", post(ssh::branch))
        .route("/v1/machines/{id}/branch", post(branch))
        .route("/v1/machines/{id}/config", get(config))
        .route("/v1/machines/{id}/logs", get(logs))
        .route("/v1/machines/{id}/{action}", post(action))
        .layer(DefaultBodyLimit::max(worker::MAX_INPUT))
        .layer(middleware::from_fn_with_state(key, auth))
        .with_state(state.clone())
        .merge(unkernel_ui::routes("/"));
    let addr = tokio::net::TcpListener::bind(options.listen).await?;
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    if generated {
        eprintln!("Generated API token: {token}")
    }
    eprintln!("Machine API listening on http://{}", addr.local_addr()?);
    let service = axum::serve(addr, app).into_future();
    tokio::pin!(service);
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut last_inventory = std::time::Instant::now() - Duration::from_secs(1);
    let result = loop {
        tokio::select! {
            result = &mut service => break result,
            _ = term.recv() => break Ok(()),
            _ = interrupt.recv() => break Ok(()),
            _ = tick.tick() => {
                let mut state = state.lock().await;
                let Store { machines, db, locks, .. } = &mut *state;
                for machine in machines.values_mut().filter(|machine| machine.live.is_some()) {
                    if let Err(error) = machine.refresh(db, locks).await {
                        eprintln!("reap machine {}: {error:#}", machine.status.id);
                    }
                }
                if inventory.receiver_count() > 0 && last_inventory.elapsed() >= Duration::from_millis(500) {
                    let json = serde_json::to_string(&machines.values().map(|m|m.status()).collect::<Vec<_>>())?;
                    inventory.send_if_modified(|previous| {
                        if previous.as_deref() == Some(&json) {return false;}
                        *previous=Some(Arc::new(json));
                        true
                    });
                    last_inventory=std::time::Instant::now();
                } else if inventory.receiver_count() == 0 {
                    inventory.send_if_modified(|previous|previous.take().is_some());
                }

            }
        }
    };
    // Serialize shutdown with active handlers. Dropping each control sender
    // closes its worker pipe and terminates the guest even if it was paused.
    let mut state = state.lock().await;
    state.closing = true;
    let Store { machines, db, .. } = &mut *state;
    for m in machines.values_mut() {
        if let Some(live) = m.live.take() {
            let store::Live {
                mut child,
                control,
                drain,
                sockets: _sockets,
                ..
            } = live;
            drop(control);
            let status = child.wait().await?;
            let _ = drain.await;
            m.record(db, "exited", Some(worker::code(status))).await?;
        }
    }
    result?;
    Ok(())
}
