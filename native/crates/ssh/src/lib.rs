// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
mod admin;
mod admin_resources;
mod cluster;
mod relocation;
mod rex_boot;
mod herdr;
mod workspace;
pub use cluster::Join;
mod config;
mod coordinator;
pub use config::Options;
mod state;
mod terminal;
mod tern;
mod wisp;
use state::{Connection, State};

use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use russh::{
    Channel, ChannelId, MethodKind,
    keys::{Algorithm, HashAlg, PrivateKey, ssh_key::LineEnding},
    server::{self, Msg, Session},
};
use std::{
    os::fd::AsFd,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const WORKER_SLOW: &str = "guest worker API timed out responding; reconnect to check your guest";
const WORKER_UNAVAILABLE: &str = "guest worker is unavailable; try again when it is reachable";

fn worker_error(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Io(_)
        | ureq::Error::ConnectionFailed
        | ureq::Error::HostNotFound
        | ureq::Error::Timeout(ureq::Timeout::Connect | ureq::Timeout::Resolve) => {
            anyhow::Error::new(e).context(WORKER_UNAVAILABLE)
        }
        ureq::Error::Timeout(_) => anyhow::Error::new(e).context(WORKER_SLOW),
        _ => e.into(),
    }
}

#[derive(Clone)]
struct Backend {
    branch_target: Option<(String, String)>,
    // A browser tab worker's owner key: its loopback proxy is the whole worker.
    tab: Option<String>,
    worker_cpus: config::WorkerCpus,
    worker_memory_mib: config::WorkerMemory,
    guest_workers: std::collections::HashMap<String, std::collections::HashSet<String>>,
    guest_scope: Option<String>,
    welcome_message: Option<String>,
    unavailable_message: Option<String>,
    capacity_message: Option<String>,
    node_id: Option<String>,
    api: url::Url,
    token: String,
    quota: serde_json::Value,
    http: ureq::Agent,
    state: State,
    shells_per_minute: u32,
    new_machines_per_hour: u32,
    max_registered_machines: u32,
}
fn host_key(path: &Path) -> Result<PrivateKey> {
    if path.exists() {
        ensure!(
            std::fs::metadata(path)?.permissions().mode() & 0o077 == 0,
            "SSH host key must be owner-only"
        );
        return Ok(PrivateKey::read_openssh_file(path)?);
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    key.write_openssh(tmp.as_file_mut(), LineEnding::LF)?;
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(path) {
        Ok(_) => Ok(key),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => host_key(path),
        Err(e) => Err(e.into()),
    }
}
fn default_path(name: &str) -> Result<PathBuf> {
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/state")))
        .context("set --host-key and --gateway-database")?;
    Ok(dir.join("unkernel").join(name))
}
pub async fn serve(o: Options) -> Result<()> {
    use tracing_subscriber::{filter::Targets, layer::SubscriberExt, util::SubscriberInitExt};
    let o = o.resolve()?;
    tracing_subscriber::registry()
        .with(Targets::new().with_target("unkernel_ssh", o.log_level))
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .try_init()
        .map_err(|e| anyhow::anyhow!("initialize gateway tracing: {e}"))?;
    let path = o
        .host_key
        .map(Ok)
        .unwrap_or_else(|| default_path("ssh_host_ed25519_key"))?;
    let (state, token) = match o.coordinator {
        Some(url) => (State::Remote(coordinator::Remote::new(url)?), String::new()),
        None => {
            let database = o
                .gateway_database
                .map(Ok)
                .unwrap_or_else(|| default_path("ssh-gateway.sqlite3"))?;
            let token = std::env::var("UNKERNEL_API_TOKEN")
                .context("set UNKERNEL_API_TOKEN to the machine API token")?;
            (State::open(&database).await?, token)
        }
    };
    let config = Arc::new(server::Config {
        methods: (&[MethodKind::PublicKey][..]).into(),
        keys: vec![host_key(&path)?],
        inactivity_timeout: Some(Duration::from_secs(600)),
        ..Default::default()
    });
    let memory = |guest: &str| {
        o.memory_mib
            .unwrap_or(if guest == "zircon" { 1920 } else { 512 })
    };
    let backend = Arc::new(Backend {
        branch_target: None,
        tab: None,
        worker_cpus: o.worker_cpus,
        worker_memory_mib: o.worker_memory_mib,
        guest_workers: o.guest_workers,
        guest_scope: None,
        welcome_message: o.welcome_message,
        unavailable_message: o.unavailable_message,
        capacity_message: o.capacity_message,
        node_id: None,
        state: state.clone(),
        shells_per_minute: o.shells_per_minute,
        new_machines_per_hour: o.new_machines_per_hour,
        max_registered_machines: o.max_registered_machines,
        api: o.api,
        token,
        quota: serde_json::json!({
            "guest": o.guest,
            "cpus": o.cpus,
            "memory_mib": memory(&o.guest),
            "daily_seconds": o.daily_seconds,
            "template": o.data_template,
            "network": o.network,
        }),
        http: ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_resolve(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .new_agent(),
    });
    // Both entry points use the same owner scope, quota and worker pin.
    let mut profiles = std::collections::HashMap::new();
    for guest in config::Guest::value_variants() {
        let value = guest.to_possible_value().expect("guest has a CLI name");
        let name = value.get_name();
        if config::pinned_profile(name) && !backend.guest_workers.contains_key(name) {
            continue;
        }
        let mut profile = (*backend).clone();
        profile.guest_scope = (name != o.guest).then(|| name.to_owned());
        profile.quota["guest"] = serde_json::json!(name);
        if name.ends_with("-vm") {
            profile.quota["network"] = serde_json::json!(true);
            let welcome = match name {
                "freebsd-vm" => "Welcome to Unkernel Sandbox. This is a FreeBSD microVM with Superlogical Rex preinstalled.",
                "openbsd-vm" => "Welcome to the OpenBSD 8.0 microVM. Its root filesystem lives in RAM and resets when stopped.",
                "netbsd-vm" => "Welcome to Unkernel Sandbox. This is a NetBSD microVM.",
                _ => "Welcome to Unkernel Sandbox. This sandbox runs in a Linux microVM with Superlogical Rex preinstalled.",
            };
            profile.welcome_message = Some(welcome.into());
        }
        if name == "zircon" {
            // The serial Starnix console boots fastest with the UP kernel.
            profile.quota["cpus"] = serde_json::json!(1);
        }
        profile.quota["memory_mib"] = serde_json::json!(memory(name));
        if let Some((_, distro, instance, mib)) = config::CONTAINER_PROFILES.iter().find(|(profile, ..)| *profile == name) {
            // The instance type fixes the container's size.
            profile.quota["network"] = serde_json::json!(true);
            profile.quota["memory_mib"] = serde_json::json!(mib);
            profile.welcome_message = Some(format!(
                "Welcome to Unkernel Sandbox. This is a {distro} container on a Cloudflare {instance} instance."
            ));
        }
        profiles.insert(name.to_owned(), Arc::new(profile));
    }
    if let Some(addr) = o.admin_listen {
        admin::listen(addr, backend.clone(), Arc::new(profiles.clone())).await?;
    }
    if let Some(addr) = o.wisp_listen {
        wisp::listen(addr, o.wisp_origins).await?;
    }
    if let Some(addr) = o.coordinator_listen {
        coordinator::listen(
            addr,
            backend.clone(),
            Arc::new(profiles.clone()),
            o.connections_per_minute,
        )
        .await?;
    }
    let mut listeners = Vec::new();
    listeners.push((
        tokio::net::TcpListener::bind(o.listen).await?,
        backend.clone(),
    ));
    for (guest, addr) in o.guest_listen {
        listeners.push((
            tokio::net::TcpListener::bind(addr).await?,
            profiles[&guest].clone(),
        ));
    }
    eprintln!("SSH listening on {}", listeners[0].0.local_addr()?);
    let username_profiles = o.guest_username.then(|| Arc::new(profiles));
    let mut tasks = tokio::task::JoinSet::new();
    let preauth = PreauthLimit {
        notices: Arc::new(tokio::sync::Semaphore::new(16)),
        slots: Arc::new(tokio::sync::Semaphore::new(o.max_unauthenticated as usize)),
        timeout: Duration::from_secs(o.auth_timeout_seconds.into()),
    };
    for (index, (listener, profile)) in listeners.into_iter().enumerate() {
        tasks.spawn(accept(
            listener,
            profile,
            username_profiles.clone(),
            config.clone(),
            o.connections_per_minute,
            preauth.clone(),
            index == 0,
        ));
    }
    tasks.join_next().await.context("missing SSH listener")??
}

type Profiles = Arc<std::collections::HashMap<String, Arc<Backend>>>;

#[derive(Clone)]
struct PreauthLimit {
    notices: Arc<tokio::sync::Semaphore>,
    slots: Arc<tokio::sync::Semaphore>,
    timeout: Duration,
}

// Before key exchange the SSH binary transport uses 8-byte alignment and no MAC.
// Send SSH_MSG_DISCONNECT (RFC 4253) so ordinary OpenSSH displays the reason.
fn unavailable_packet(message: &str) -> Vec<u8> {
    let mut payload = vec![1];
    payload.extend_from_slice(&12u32.to_be_bytes()); // SSH_DISCONNECT_TOO_MANY_CONNECTIONS
    payload.extend_from_slice(&(message.len() as u32).to_be_bytes());
    payload.extend_from_slice(message.as_bytes());
    payload.extend_from_slice(&0u32.to_be_bytes()); // empty language tag
    let padding = 4 + (8 - (5 + payload.len() + 4) % 8) % 8;
    let mut packet = b"SSH-2.0-unkernel\r\n".to_vec();
    packet.extend_from_slice(&((1 + payload.len() + padding) as u32).to_be_bytes());
    packet.push(padding as u8);
    packet.extend(payload);
    packet.extend_from_slice(&rand::random::<[u8; 16]>()[..padding]);
    packet
}

fn refuse(mut socket: tokio::net::TcpStream, packet: Option<&Arc<[u8]>>, limit: &PreauthLimit) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(packet) = packet else { return };
    let Ok(slot) = limit.notices.clone().try_acquire_owned() else {
        return;
    };
    let packet = packet.clone();
    tokio::spawn(async move {
        let _slot = slot;
        let send = async {
            socket.write_all(&packet).await?;
            socket.shutdown().await?;
            // OpenSSH sends its identification and KEXINIT before reading the
            // disconnect. Closing with unread input can replace it with a TCP reset.
            let mut input = socket.take(16384);
            tokio::io::copy(&mut input, &mut tokio::io::sink()).await
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), send).await;
    });
}

async fn accept(
    listener: tokio::net::TcpListener,
    backend: Arc<Backend>,
    username_profiles: Option<Profiles>,
    config: Arc<server::Config>,
    connections_per_minute: u32,
    preauth: PreauthLimit,
    prune_events: bool,
) -> Result<()> {
    let state = backend.state.clone();
    let refusal = backend
        .unavailable_message
        .as_deref()
        .map(|s| Arc::<[u8]>::from(unavailable_packet(s)));
    tracing::info!(listen=%listener.local_addr()?,connections_per_minute,shells_per_minute=backend.shells_per_minute,guest=%backend.quota["guest"],"gateway started");
    let mut cleanup = tokio::time::interval(Duration::from_secs(3600));
    loop {
        let (socket, peer) = tokio::select! {
            accepted=listener.accept()=>accepted?,
            _=cleanup.tick(), if prune_events=>{
                if let Err(error)=state.prune().await {tracing::error!(%error,"gateway database cleanup failed");}
                continue;
            }
        };
        let Ok(permit) = preauth.slots.clone().try_acquire_owned() else {
            refuse(socket, refusal.as_ref(), &preauth);
            continue;
        };
        let deadline = tokio::time::Instant::now() + preauth.timeout;
        let ip = peer.ip().to_canonical().to_string();
        let admitted =
            match tokio::time::timeout_at(deadline, state.admit("ip", &ip, connections_per_minute))
                .await
            {
                Err(_) => {
                    refuse(socket, refusal.as_ref(), &preauth);
                    continue;
                }
                Ok(Ok(value)) => value,
                Ok(Err(error)) => {
                    tracing::error!(%error,"peer admission unavailable");
                    refuse(socket, refusal.as_ref(), &preauth);
                    continue;
                }
            };
        if !admitted {
            // Coalesce repeat denials so a single peer cannot flood the event log.
            if state.admit("ip_notice", &ip, 1).await.unwrap_or(false) {
                state
                    .connection(peer)
                    .event("rate_limited", None, None, Some("peer_ip"))
                    .await;
            }
            continue;
        }
        let shutdown = match socket.as_fd().try_clone_to_owned() {
            Ok(fd) => std::net::TcpStream::from(fd),
            Err(error) => {
                tracing::warn!(%error, "cannot arm SSH authentication deadline");
                continue;
            }
        };
        let timer = tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            // run_stream owns the transport even after its session task is spawned.
            let _ = shutdown.shutdown(std::net::Shutdown::Both);
        });
        let trace = Arc::new(state.connection(peer));
        let handler = Client {
            workspace_login: false,
            preauth: Some(Preauth {
                _permit: permit,
                timer,
            }),
            username_profiles: username_profiles.clone(),
            backend: backend.clone(),
            trace: trace.clone(),
            key: None,
            pending: Default::default(),
            channel_admission: Default::default(),
            tasks: Default::default(),
        };
        let config = config.clone();
        tokio::spawn(async move {
            trace.event("connected", None, None, None).await;
            let result = async {
                if config.nodelay {
                    socket.set_nodelay(true)?;
                }
                server::run_stream(config, socket, handler).await?.await
            }
            .await;
            trace
                .event(
                    "disconnected",
                    None,
                    None,
                    result.err().map(|_| "transport_closed"),
                )
                .await;
        });
    }
}
struct Preauth {
    _permit: tokio::sync::OwnedSemaphorePermit,
    timer: tokio::task::JoinHandle<()>,
}
impl Drop for Preauth {
    fn drop(&mut self) {
        self.timer.abort();
    }
}
struct Client {
    workspace_login: bool,
    preauth: Option<Preauth>,
    username_profiles: Option<Profiles>,
    trace: Arc<Connection>,
    backend: Arc<Backend>,
    key: Option<(String, String)>,
    pending: std::collections::HashMap<ChannelId, PendingChannel>,
    channel_admission: Arc<tokio::sync::OnceCell<()>>,
    tasks: std::collections::HashMap<ChannelId, tokio::task::JoinHandle<()>>,
}
struct PendingChannel {
    channel: Channel<Msg>,
    size: (u16, u16),
    color_terminal: bool,
}
impl PendingChannel {
    fn new(channel: Channel<Msg>) -> Self {
        Self {
            channel,
            size: (24, 80),
            color_terminal: false,
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        for (_, task) in self.tasks.drain() {
            task.abort();
        }
    }
}
enum ExecOperation {
    TernSetup,
    Rex(&'static str),
    Herdr(herdr::Operation),
}

impl Client {
    fn channel_available(&mut self) -> bool {
        // When we close first, russh can consume the peer's close acknowledgement
        // without calling channel_close. Only live tasks occupy channel slots.
        self.tasks.retain(|_, task| !task.is_finished());
        self.key.is_some() && self.pending.len() + self.tasks.len() < 16
    }

    fn begin_session(
        &mut self,
        id: ChannelId,
        s: &mut Session,
        operation: Option<ExecOperation>,
    ) -> Result<()> {
        let Some(pending) = self.pending.remove(&id) else {
            s.channel_failure(id)?;
            return Ok(());
        };
        s.channel_success(id)?;
        self.start_channel(pending, operation)
    }

    fn start_channel(
        &mut self,
        pending: PendingChannel,
        operation: Option<ExecOperation>,
    ) -> Result<()> {
        let (key, public_key) = self.key.clone().context("missing authenticated key")?;
        let backend = self.backend.clone();
        let PendingChannel {
            channel: mut ch,
            size,
            color_terminal,
        } = pending;
        let workspace_login = self.workspace_login;
        let channel_admission = self.channel_admission.clone();
        let trace = self.trace.clone();
        let id = ch.id();
        self.tasks.insert(
            id,
            tokio::spawn(async move {
                let exec = operation.is_some();
                let result = async {
                    // Background control sessions and forwards can reconnect in bursts.
                    // Reserve a separate per-key allowance for interactive logins.
                    let (scope, subject) = match &operation {
                        Some(ExecOperation::Herdr(_)) => ("herdr", format!("{}:{}", key, backend.owner_key(&key))),
                        Some(ExecOperation::Rex(_)) => ("rex", format!("{}:{}", key, backend.owner_key(&key))),
                        Some(ExecOperation::TernSetup) => ("key", key.clone()),
                        None => ("shell", key.clone()),
                    };
                    let admit = || async {
                        ensure!(
                            backend
                                .state
                                .admit(scope, &subject, backend.shells_per_minute)
                                .await
                                .context("SSH admission unavailable")?,
                            "SSH shell rate limit reached"
                        );
                        Ok::<(), anyhow::Error>(())
                    };
                    if operation.is_some() {
                        channel_admission.get_or_try_init(admit).await?;
                    } else {
                        admit().await?;
                    }
                    if workspace_login {
                        ensure!(operation.is_none(), "use an interactive SSH session for the dashboard");
                        let link = workspace::issue(&backend, &key).await?;
                        ch.data_bytes(format!("\r\nOpen your private guest dashboard in a browser. This link expires in 10 minutes.\r\n\r\n{link}\r\n\r\n").into_bytes()).await?;
                        return Ok(0);
                    }
                    if let Some(operation) = operation {
                        return match operation {
                            ExecOperation::TernSetup => tern::serve(&mut ch, backend.clone(), &key, &public_key, &trace).await,
                            ExecOperation::Rex(op) => rex_boot::serve(
                                &mut ch, backend.clone(), &key, &public_key, trace.clone(), op,
                            ).await,
                            ExecOperation::Herdr(op) => herdr::serve(
                                &mut ch, backend.clone(), &key, &public_key, &trace, op,
                            ).await,
                        };
                    }
                    terminal::run(
                        terminal::Transport::Ssh(&mut ch),
                        backend.clone(),
                        &key,
                        &public_key,
                        size,
                        color_terminal,
                        &trace,
                        None,
                    )
                    .await
                }
                .await;
                let code = match result {
                    Ok(code) => {
                        trace.event("shell_closed", Some(&key), None, None).await;
                        code
                    }
                    Err(e) => {
                        let message = e.to_string();
                        let reason_text = message
                            .split_once(". ")
                            .map_or(message.as_str(), |(first, _)| first);
                        let (event, reason) = match reason_text {
                            "SSH admission unavailable" | "SSH coordinator unavailable" => {
                                ("shell_failed", "admission_unavailable")
                            }
                            WORKER_SLOW => ("shell_failed", "worker_response_timeout"),
                            WORKER_UNAVAILABLE => ("shell_failed", "worker_unavailable"),
                            "SSH shell rate limit reached" => ("rate_limited", "public_key"),
                            "resource limit reached: daily running time" => {
                                ("quota_refused", "daily_running_time")
                            }
                            "resource limit reached: new machine registrations per hour" => {
                                ("quota_refused", "registration_hour")
                            }
                            "resource limit reached: new registrations paused" => {
                                ("quota_refused", "registrations_paused")
                            }
                            "resource limit reached: registered machine limit" => {
                                ("quota_refused", "registration_total")
                            }
                            "resource limit reached: no reachable worker can admit this guest" => {
                                ("quota_refused", "no_eligible_worker")
                            }
                            "resource limit reached: disk space" => ("quota_refused", "disk"),
                            "resource limit reached: vCPUs" => ("quota_refused", "cpu"),
                            "resource limit reached: memory" => ("quota_refused", "memory"),
                            m if m.starts_with("resource limit reached: no worker can start ")
                                && m.contains(" at capacity") =>
                            {
                                ("quota_refused", "no_eligible_worker")
                            }
                            _ => (
                                "shell_failed",
                                e.downcast_ref::<terminal::ClaimError>()
                                    .map_or("terminal_or_api_error", |error| error.reason),
                            ),
                        };
                        trace.event(event, Some(&key), None, Some(reason)).await;
                        let display = match reason {
                            "admission_unavailable" => backend.unavailable_message.as_deref(),
                            "no_eligible_worker" | "cpu" | "disk" | "memory" => {
                                backend.capacity_message.as_deref()
                            }
                            _ => None,
                        };
                        let display = match display {
                            Some(notice) => terminal::notice(notice, color_terminal),
                            None => message,
                        };
                        let message = format!("unkernel: {display}\r\n").into_bytes();
                        if exec {
                            let _ = ch.extended_data_bytes(1, message).await;
                        } else {
                            let _ = ch.data_bytes(message).await;
                        }
                        1
                    }
                };
                let _ = ch.exit_status(code).await;
                let _ = ch.eof().await;
                let _ = ch.close().await;
            }),
        );
        Ok(())
    }
}
impl server::Handler for Client {
    type Error = anyhow::Error;
    async fn auth_publickey(
        &mut self,
        username: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth> {
        if config::pinned_profile(username) && self.backend.quota["guest"] != username
            && !self.username_profiles.as_ref().is_some_and(|profiles| profiles.contains_key(username)) {
            return Ok(server::Auth::reject());
        }
        if let Some(profile) = self
            .username_profiles
            .as_ref()
            .and_then(|profiles| profiles.get(username))
        {
            self.backend = profile.clone();
        } else if workspace::tabs::is_name(username)
            && let Some((owner, port, token)) = self.backend.state.tab_route(username).await?
        {
            // A browser tab worker: the name alone selects it, any key may log in.
            let mut profile = (*self.backend).clone();
            profile.api = format!("http://127.0.0.1:{port}").parse()?;
            profile.token = token;
            profile.node_id = None;
            profile.guest_scope = None;
            profile.branch_target = None;
            profile.quota["guest"] = serde_json::json!("debian");
            profile.quota["network"] = serde_json::json!(true);
            profile.welcome_message =
                Some("Welcome to Unkernel Sandbox. This guest runs in a browser tab.".into());
            profile.tab = Some(owner);
            self.backend = Arc::new(profile);
        }
        self.workspace_login = username == "ui" && workspace::origin().is_some();
        let fp = key.public_key.fingerprint(HashAlg::Sha256);
        let fingerprint: String = fp.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        if username.starts_with("branch-") {
            let Some((owner, os)) = self.backend.state.branch_login(&fingerprint, username).await? else {
                return Ok(server::Auth::reject());
            };
            let mut profile = (**self.username_profiles.as_ref().and_then(|profiles| profiles.get(&os)).unwrap_or(&self.backend)).clone();
            profile.quota["guest"] = serde_json::json!(os);
            let worker = Arc::new(profile).place(&owner, &fingerprint).await?;
            let usage = workspace::usage(worker.clone(),owner.clone()).await.map_err(|_| anyhow::anyhow!("branch unavailable"))?;
            let Some(id) = usage["id"].as_str().filter(|_| usage["parent_id"].is_string()) else {
                return Ok(server::Auth::reject());
            };
            let mut backend = (*worker).clone();
            backend.branch_target = Some((owner, id.to_owned()));
            self.backend = Arc::new(backend);
        }
        self.trace
            .event("authenticated", Some(&fingerprint), None, None)
            .await;
        self.key = Some((fingerprint, key.public_key.to_openssh()?));
        Ok(server::Auth::Accept)
    }
    async fn auth_succeeded(&mut self, _: &mut Session) -> Result<()> {
        self.preauth.take();
        Ok(())
    }
    async fn channel_open_session(
        &mut self,
        ch: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<()> {
        if self.channel_available() {
            self.pending.insert(ch.id(), PendingChannel::new(ch));
            reply.accept().await;
        }
        Ok(())
    }
    async fn pty_request(
        &mut self,
        id: ChannelId,
        term: &str,
        w: u32,
        h: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        s: &mut Session,
    ) -> Result<()> {
        let Some(pending) = self.pending.get_mut(&id) else {
            s.channel_failure(id)?;
            return Ok(());
        };
        pending.size = terminal::size(w, h);
        pending.color_terminal = !term.is_empty() && term != "dumb";
        s.channel_success(id)?;
        Ok(())
    }
    async fn shell_request(&mut self, id: ChannelId, s: &mut Session) -> Result<()> {
        self.begin_session(id, s, None)
    }
    async fn channel_close(&mut self, id: ChannelId, _: &mut Session) -> Result<()> {
        self.pending.remove(&id);
        if let Some(task) = self.tasks.remove(&id) {
            task.abort();
        }
        Ok(())
    }
    async fn env_request(
        &mut self,
        id: ChannelId,
        _: &str,
        _: &str,
        s: &mut Session,
    ) -> Result<()> {
        s.channel_failure(id)?;
        Ok(())
    }
    async fn exec_request(&mut self, id: ChannelId, command: &[u8], s: &mut Session) -> Result<()> {
        if command == b"/bin/sh -s" && !self.workspace_login
            && self.backend.quota["guest"].as_str().is_some_and(|name|
                !matches!(name.trim_end_matches("-vm"), "freebsd" | "netbsd" | "openbsd" | "xnu" | "zircon"))
        {
            return self.begin_session(id, s, Some(ExecOperation::TernSetup));
        }
        // Herdr Core opens an SSH control connection with `exit` before dialing the guest.
        if command == b"exit" && !self.workspace_login && herdr::supported(&self.backend) {
            if self.pending.remove(&id).is_some() {
                s.channel_success(id)?;
                s.exit_status_request(id, 0)?;
                s.close(id)?;
            } else {
                s.channel_failure(id)?;
            }
            return Ok(());
        }
        if !self.workspace_login && herdr::supported(&self.backend)
            && let Some(operation) = herdr::Operation::parse(command)
        {
            return self.begin_session(id, s, Some(ExecOperation::Herdr(operation)));
        }
        // Rex 1.x probes POSIX over SSH, with a direct status command as fallback.
        let operation = match command {
            br#"sh -c 'case "${REX_AUTOSTART-}" in ""|1|t|T|true|TRUE|True) GODEBUG= rex server start --json;; *) GODEBUG= rex server status --json;; esac'"# |
            b"rex __internal autostart-status" => "status",
            b"rex __internal dial-stdio" | b"sh -c 'GODEBUG= exec rex __internal dial-stdio'" => "dial",
            // Both Rex transports name the socket returned by the guest status probe.
            // Route either spelling to the fixed guest operation.
            cmd if cmd.strip_prefix(b"rex -S /")
                .and_then(|s| s.strip_suffix(b" __internal dial-stdio"))
                .or_else(|| cmd.strip_prefix(b"sh -c 'GODEBUG= exec rex -S /")
                    .and_then(|s| s.strip_suffix(b" __internal dial-stdio'")))
                .is_some_and(|path| (path.ends_with(b"/rex/run/server.sock") || path.ends_with(b"/rex/server.sock"))
                    && path.iter().all(|c| c.is_ascii_alphanumeric() || b"/._-".contains(c))) => "dial",
            _ => { s.channel_failure(id)?; return Ok(()); }
        };
        self.begin_session(id, s, Some(ExecOperation::Rex(operation)))
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        ch: Channel<Msg>,
        host: &str,
        port: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<()> {
        let Ok(port) = u16::try_from(port) else {
            return Ok(());
        };
        if self.workspace_login
            || port == 0
            || !(host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1")
            || !self.channel_available()
        {
            return Ok(());
        }
        let (key, public_key) = self.key.clone().context("missing authenticated key")?;
        let backend = self.backend.clone();
        let trace = self.trace.clone();
        let admission = self.channel_admission.clone();
        self.tasks.insert(
            ch.id(),
            tokio::spawn(async move {
                let admitted = admission
                    .get_or_try_init(|| async {
                        ensure!(
                            backend
                                .state
                                .admit("key", &key, backend.shells_per_minute)
                                .await?,
                            "SSH forward rate limit reached"
                        );
                        Ok::<(), anyhow::Error>(())
                    })
                    .await;
                if admitted.is_ok()
                    && let Err(e) =
                        terminal::forward(ch, reply, port, backend, &key, &public_key, &trace).await
                {
                    tracing::debug!(%e, "guest port forward closed");
                }
            }),
        );
        Ok(())
    }

    async fn channel_open_direct_streamlocal(
        &mut self,
        ch: Channel<Msg>,
        path: &str,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<()> {
        // Only the guest's Rex service is reachable. The supplied path is never opened.
        if self.channel_available()
            && (path.ends_with("/rex/server.sock") || path.ends_with("/rex/run/server.sock"))
        {
            reply.accept().await;
            self.start_channel(PendingChannel::new(ch), Some(ExecOperation::Rex("dial")))?;
        }
        Ok(())
    }
    async fn subsystem_request(&mut self, id: ChannelId, _: &str, s: &mut Session) -> Result<()> {
        s.channel_failure(id)?;
        Ok(())
    }
}
