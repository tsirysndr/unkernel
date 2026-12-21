// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::{Backend, Connection, terminal};
use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use futures_util::{SinkExt, StreamExt};
use russh::{Channel, server::Msg};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    sync::{OnceCell, watch},
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        handshake::server::{Request, Response},
        http::HeaderValue,
    },
};

const CONTROL: &str = "rex.control.v1";
const DATA: &str = "rex.data.terminal.v1";
type Ws = WebSocketStream<DuplexStream>;
type Status = Result<V, String>;

#[derive(Clone)]
struct Guest {
    machine: Arc<OnceCell<terminal::RexMachine>>,
    backend: Arc<Backend>,
    key: String,
    public: String,
    trace: Arc<Connection>,
}
impl Guest {
    async fn sandbox(&self, wake: bool) -> Result<()> {
        let owner = self.backend.owner_key(&self.key);
        let worker = if self.backend.branch_target.is_some() {
            self.backend.clone()
        } else {
            self.backend.place(&owner, &self.key).await?
        };
        worker.automatic_with_wake(&owner, wake, wake).await?;
        Ok(())
    }

    fn open(&self, op: &'static str) -> (DuplexStream, tokio::task::JoinHandle<Result<u32>>) {
        let (stream, peer) = tokio::io::duplex(65536);
        let guest = self.clone();
        let task = tokio::spawn(async move {
            terminal::run(
                terminal::Transport::Rex(peer, &guest.machine),
                guest.backend,
                &guest.key,
                &guest.public,
                (24, 80),
                false,
                &guest.trace,
                Some(op),
            )
            .await
        });
        (stream, task)
    }
    async fn websocket(&self, path: &str, protocol: &str) -> Result<Ws> {
        let (stream, _) = self.open("dial");
        let mut request = format!("ws://localhost/api/{path}").into_client_request()?;
        request
            .headers_mut()
            .insert("Sec-WebSocket-Protocol", HeaderValue::from_str(protocol)?);
        Ok(tokio_tungstenite::client_async(request, stream).await?.0)
    }
    async fn discover(&self) -> Result<V> {
        // Rex can report a startup timeout while its daemon is still booting.
        // Keep the desktop session attached while the guest finishes starting.
        let mut retries = 0;
        let status: V = loop {
            let (stream, task) = self.open("status");
            let mut bytes = Vec::new();
            stream.take(65537).read_to_end(&mut bytes).await?;
            ensure!(bytes.len() <= 65536, "oversized guest discovery response");
            match task.await?? {
                0 => break serde_json::from_slice(&bytes)?,
                1 if retries < 2 => {
                    retries += 1;
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
                code => anyhow::bail!("guest discovery exited with status {code}"),
            }
        };
        ensure!(
            status["host_id"].is_string() && status["endpoint"].is_string(),
            "invalid guest discovery"
        );
        // A worker can return cached discovery while its guest is restarting.
        // Confirm that the desktop protocol can complete a live handshake.
        loop {
            let probe = async {
                let mut control = self.websocket("control", CONTROL).await?;
                send(&mut control, &hello()).await?;
                ensure!(
                    recv(&mut control).await?["type"] == "welcome",
                    "guest refused Rex hello"
                );
                if let Some(machine) = self.machine.get() {
                    let distro = self.backend.quota["guest"].as_str().unwrap_or("alpine");
                    let new = format!("{distro} {}", machine.name);
                    if let Err(error) =
                        migrate_labels(&self.backend.state, &mut control, distro, &new).await
                    {
                        tracing::warn!(%error, "could not migrate legacy Rex labels");
                    }
                }
                Ok::<_, anyhow::Error>(())
            };
            match tokio::time::timeout(Duration::from_secs(90), probe).await {
                Ok(Ok(())) => break,
                Ok(Err(error)) if error.to_string() == terminal::SANDBOX_STOPPED => return Err(error),
                _ => {}
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        Ok(status)
    }
}
fn uuid() -> String {
    let n = (rand::random::<u128>() & !(0xf000_u128 << 64 | 0xc000_u128 << 48))
        | (0x4000_u128 << 64 | 0x8000_u128 << 48);
    let s = format!("{n:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &s[..8],
        &s[8..12],
        &s[12..16],
        &s[16..20],
        &s[20..]
    )
}
struct Ids {
    session: String,
    window: String,
    block: String,
    layer: String,
}
fn bootstrap_layout(args: &V) -> bool {
    args["initial_windows"].as_array().is_some_and(|windows| {
        windows.len() == 1
            && windows[0]["layout"]["block"]["flavor"] == "com.superlogical.terminal.shell"
            && windows[0]["layout"]["block"]["options"]
                .as_object()
                .is_none_or(|options| options.is_empty())
    })
}

impl Ids {
    fn needs_guest(&self, method: &str, args: &V) -> bool {
        matches!(method, "target.resolve" | "session.list")
            || (method == "session.create" && !bootstrap_layout(args))
            || args["session_id"]
                .as_str()
                .is_some_and(|id| id != self.session)
            || args["block_id"].as_str().is_some_and(|id| id != self.block)
    }

    fn route_request(&self, request: &mut V, guest: &Ids) {
        translate(request, self, guest);
        if request["method"] == "target.resolve" {
            let args = &mut request["payload"];
            // The bootstrap advertised this session as the client's default.
            // A fully qualified block can belong to another session.
            let explicit_block = args["queries"].as_array().is_some_and(|queries| {
                queries
                    .iter()
                    .filter_map(V::as_str)
                    .any(|id| id.starts_with("block:") && id != guest.block)
            });
            if !explicit_block
                && (args["context"].is_null() || args["context"].is_object())
                && args["context"]["session_id"].is_null()
            {
                args["context"]["session_id"] = json!(guest.session);
            }
            if let Some(scope) = args["scope"].as_object_mut() {
                for key in ["session", "window"] {
                    if let Some(selector) = scope.get_mut(key) {
                        translate(selector, self, guest);
                    }
                }
            }
        }
    }

    fn for_owner(profile: &str, key: &str) -> Self {
        // A desktop can retain these IDs across guest and gateway restarts.
        let id = |kind: &str| {
            let digest = Sha256::digest(format!("unkernel-rex/{profile}/{key}/{kind}").as_bytes());
            let mut bytes: [u8; 16] = digest[..16].try_into().unwrap();
            bytes[6] = (bytes[6] & 15) | 0x80;
            bytes[8] = (bytes[8] & 63) | 0x80;
            let n = u128::from_be_bytes(bytes);
            let s = format!("{n:032x}");
            format!(
                "{kind}:{}-{}-{}-{}-{}",
                &s[..8],
                &s[8..12],
                &s[12..16],
                &s[16..20],
                &s[20..]
            )
        };
        Self {
            session: id("session"),
            window: id("window"),
            block: id("block"),
            layer: id("layer"),
        }
    }

    fn referenced(&self, value: &V) -> bool {
        match value {
            V::String(s) => [&self.session, &self.window, &self.block, &self.layer].contains(&s),
            V::Array(a) => a.iter().any(|v| self.referenced(v)),
            V::Object(a) => a.values().any(|v| self.referenced(v)),
            _ => false,
        }
    }
}
// The registry is private to the authenticated host profile and key. Connections
// hold a strong reference to their own boot, including across SSH multiplexers.
struct Boot {
    guest: Guest,
    name: String,
    host: OnceCell<String>,
    instance: String,
    created: Instant,
    ids: Ids,
    status: watch::Sender<Option<Status>>,
    cold: AtomicBool,
    real: OnceCell<Ids>,
    opened: watch::Sender<bool>,
    tickets: Arc<Mutex<HashMap<[u8; 16], Instant>>>,
    clients: Mutex<HashMap<String, (String, Instant)>>,
}
type Entries = HashMap<(String, String, String), (Arc<Boot>, Instant)>;
static BOOTS: OnceLock<Mutex<Entries>> = OnceLock::new();
fn boot(guest: Guest, probe: bool, stopped: bool) -> Result<Arc<Boot>> {
    let name = guest.backend.quota["guest"]
        .as_str()
        .unwrap_or("alpine")
        .to_owned();
    let identity_key = guest.backend.branch_target.as_ref().map_or(&guest.key, |(owner,_)| owner);
    let key = (
        guest.backend.api.to_string(),
        name.clone(),
        identity_key.clone(),
    );
    let mut entries = BOOTS.get_or_init(Default::default).lock().unwrap();
    entries.retain(|_, (b, t)| {
        Arc::strong_count(b) > 1 || t.elapsed() < Duration::from_secs(60) || b.has_terminal_tickets()
    });
    if let Some((b, t)) = entries.get_mut(&key) {
        // A fresh SSH status probe may follow a worker or guest restart.
        // Keep pending boot tickets on their original handoff.
        if stopped == b.stopped() && (!probe
            || b.created.elapsed() < Duration::from_secs(30)
            || (b.cold.load(Ordering::Acquire) && b.real.get().is_none())
            || b.has_terminal_tickets())
        {
            *t = Instant::now();
            if probe && !stopped {
                b.retry();
            }
            return Ok(b.clone());
        }
    }
    ensure!(
        entries.contains_key(&key) || entries.len() < 512,
        "too many active Rex guests"
    );
    // A data connection may arrive over a separate SSH channel after the
    // boot object was refreshed. Carry tickets for the same authenticated guest.
    let tickets = entries.get(&key).map(|(boot, _)| boot.tickets.clone()).unwrap_or_default();
    let (tx, _) = watch::channel(stopped.then(|| Err(terminal::SANDBOX_STOPPED.into())));
    let b = Arc::new(Boot {
        ids: Ids::for_owner(&name, identity_key),
        guest,
        name,
        host: OnceCell::new(),
        instance: uuid(),
        created: Instant::now(),
        status: tx,
        cold: AtomicBool::new(false),
        real: OnceCell::new(),
        opened: watch::channel(false).0,
        tickets,
        clients: Default::default(),
    });
    if !stopped {
        b.discover();
    }
    entries.insert(key, (b.clone(), Instant::now()));
    Ok(b)
}
async fn status(boot: &Boot) -> Result<V> {
    let mut rx = boot.status.subscribe();
    let v = rx.wait_for(|s| s.is_some()).await?.clone().unwrap();
    v.map_err(|e| anyhow!(e))
}
fn discovery(b: &Boot) -> V {
    json!({"host_id":b.host.get(),"instance_id":b.instance,"pid":1,"started_at":"1970-01-01T00:00:00Z","endpoint":"unix:///run/rex/server.sock","listeners":[{"endpoint":"unix:///run/rex/server.sock","addresses":["/run/rex/server.sock"],"transport":"unix","admission":"peer_credentials","primary":true}],"api_revision":31,"rex_version":"1.0.1","config":{"generation":1,"hash":"unkernel-boot"},"tailscale":{"state":"disabled","allow_tailnet_members":false},"session_count":1,"exit_empty":false,"started":false})
}
pub(super) async fn serve(
    ch: &mut Channel<Msg>,
    backend: Arc<Backend>,
    key: &str,
    public: &str,
    trace: Arc<Connection>,
    op: &'static str,
) -> Result<u32> {
    if let Some(name @ ("openbsd" | "netbsd" | "netbsd-vm" | "openbsd-vm")) = backend.quota["guest"].as_str() {
        bail!("{name} is SSH-only. Open an interactive SSH connection to this guest.");
    }
    // Refuse deleted accounts before returning a synthetic boot session, even
    // if this gateway still has the previous session cached.
    let guest = Guest {
        machine: Default::default(),
        backend,
        key: key.into(),
        public: public.into(),
        trace,
    };
    let stopped = match guest.sandbox(false).await {
        Ok(()) => false,
        Err(error) if error.to_string() == terminal::SANDBOX_STOPPED => true,
        Err(error) => return Err(error),
    };
    let b = boot(guest, op == "status", stopped)?;
    if !b.cold.load(Ordering::Acquire) {
        match tokio::time::timeout(Duration::from_millis(750), status(&b)).await {
            Ok(Ok(mut v)) if !b.cold.load(Ordering::Acquire) => {
                let actual = v["host_id"].as_str().context("missing Rex host ID")?;
                let canonical = b.identity(actual).await?;
                v["host_id"] = json!(canonical);
                if op == "status" {
                    ch.data_bytes(serde_json::to_vec(&v)?).await?;
                    return Ok(0);
                }
                return channel(ch, b, true).await;
            }
            Ok(Err(_)) => b.cold.store(true, Ordering::Release),
            _ => b.cold.store(true, Ordering::Release),
        }
    }
    b.identity(&uuid()).await?;
    if op == "status" {
        ch.data_bytes(serde_json::to_vec(&discovery(&b))?).await?;
        return Ok(0);
    }
    channel(ch, b, false).await
}
async fn channel(ch: &mut Channel<Msg>, b: Arc<Boot>, alias_only: bool) -> Result<u32> {
    let (mut bridge, stream) = tokio::io::duplex(65536);
    let (mut rx, mut tx) = tokio::io::split(&mut bridge);
    let mut output = ch.make_writer();
    let mut input = ch.make_reader();
    let relay = async {
        let to_guest = async {
            tokio::io::copy(&mut input, &mut tx).await?;
            tx.shutdown().await?;
            Ok::<(), std::io::Error>(())
        };
        let from_guest = async {
            tokio::io::copy(&mut rx, &mut output).await?;
            Ok::<(), std::io::Error>(())
        };
        tokio::try_join!(to_guest, from_guest)?;
        Ok::<(), anyhow::Error>(())
    };
    tokio::select! {r=front(b,stream,alias_only)=>r?,r=relay=>r?}
    Ok(0)
}
async fn front(b: Arc<Boot>, stream: DuplexStream, alias_only: bool) -> Result<()> {
    let mut data = false;
    let ws = tokio_tungstenite::accept_hdr_async_with_config(
        stream,
        |req: &Request, mut res: Response| {
            let protocol = match req.uri().path() {
                "/api/control" => CONTROL,
                "/api/data" => {
                    data = true;
                    DATA
                }
                _ => "",
            };
            if protocol.is_empty()
                || req
                    .headers()
                    .get("Sec-WebSocket-Protocol")
                    .and_then(|v| v.to_str().ok())
                    != Some(protocol)
            {
                return Err(tokio_tungstenite::tungstenite::http::Response::builder()
                    .status(400)
                    .body(None)
                    .unwrap());
            }
            res.headers_mut()
                .insert("Sec-WebSocket-Protocol", HeaderValue::from_static(protocol));
            Ok(res)
        },
        Some(
            tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
                .max_message_size(Some(1048576)),
        ),
    )
    .await?;
    if data {
        data_stream(&b, ws).await
    } else {
        control(&b, ws, alias_only).await
    }
}
async fn send(ws: &mut Ws, v: &V) -> Result<()> {
    ws.send(Message::Text(v.to_string().into())).await?;
    Ok(())
}
async fn recv(ws: &mut Ws) -> Result<V> {
    loop {
        match ws.next().await.context("Rex stream closed")?? {
            Message::Text(s) => return Ok(serde_json::from_str(&s)?),
            Message::Ping(_) | Message::Pong(_) => {}
            _ => bail!("Rex control stream closed"),
        }
    }
}
async fn upstream(b: &Boot, hello: &V) -> Result<(Ws, String)> {
    let mut ws = b.guest.websocket("control", CONTROL).await?;
    let mut hello = hello.clone();
    hello
        .as_object_mut()
        .context("expected hello")?
        .remove("reconnect_token");
    send(&mut ws, &hello).await?;
    let welcome = recv(&mut ws).await?;
    ensure!(welcome["type"] == "welcome", "guest refused handshake");
    let id = welcome["client"]["id"]
        .as_str()
        .context("missing guest client ID")?;
    Ok((ws, id.to_owned()))
}
fn hello() -> V {
    json!({"type":"hello","protocol_version":1,"api_revision":31,"api_min_revision":0,"client":{"kind":"app","name":"unkernel boot"}})
}
async fn call(ws: &mut Ws, method: &str, payload: V) -> Result<V> {
    let id = uuid();
    send(
        ws,
        &json!({"type":"request","id":id,"method":method,"payload":payload}),
    )
    .await?;
    loop {
        let v = recv(ws).await?;
        if v["type"] == "response" && v["id"] == id {
            ensure!(v["error"].is_null(), "guest {method}: {}", v["error"]);
            return Ok(v["payload"].clone());
        }
    }
}
// Keep the first canonical session and reserve distinct labels for any
// additional sessions created by an earlier boot or label migration.
async fn migration_labels(
    state: &super::State,
    sessions: &[V],
    distro: &str,
    new: &str,
) -> Result<Vec<Option<String>>> {
    let mut used: HashSet<String> = sessions
        .iter()
        .filter_map(|s| s["label"].as_str().map(str::to_owned))
        .collect();
    let mut result = vec![None; sessions.len()];
    let mut kept = false;
    for (target, session) in result.iter_mut().zip(sessions) {
        let Some(label) = session["label"].as_str() else {
            continue;
        };
        if label == new && !kept {
            kept = true;
            continue;
        }
        let legacy_id = label.split_once(' ').is_some_and(|(os, id)| {
            os == distro && id.len() == 8 && id.bytes().all(|c| c.is_ascii_hexdigit())
        });
        let numbered = label
            .strip_prefix(new)
            .and_then(|s| s.strip_prefix(" ("))
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|n| n >= 2);
        if label != new && !legacy_id && !numbered {
            continue;
        }
        if used.insert(new.to_owned()) {
            *target = Some(new.to_owned());
            continue;
        }
        let id = session["session_id"]
            .as_str()
            .context("missing guest session ID")?;
        for attempt in 0u64.. {
            let key = format!("rex-session/{distro}/{id}/{attempt}");
            let candidate = format!("{distro} {}", state.rex_name(&key).await?);
            if used.insert(candidate.clone()) {
                *target = Some(candidate);
                break;
            }
        }
    }
    Ok(result)
}

async fn migrate_labels(state: &super::State, ws: &mut Ws, distro: &str, new: &str) -> Result<()> {
    let list = call(ws, "session.list", json!({})).await?;
    let sessions = list["sessions"]
        .as_array()
        .context("missing guest sessions")?;
    for (session, label) in sessions
        .iter()
        .zip(migration_labels(state, sessions, distro, new).await?)
    {
        let Some(label) = label else { continue };
        let id = session["session_id"]
            .as_str()
            .context("missing session ID")?;
        let attached = call(ws, "session.attach", json!({"session_id":id})).await?;
        for window in attached["view"]["windows"]
            .as_array()
            .context("missing session windows")?
        {
            if window["label"] == session["label"] {
                call(
                    ws,
                    "session.set_window_label",
                    json!({"session_id":id,"window_id":window["window_id"],"label":label}),
                )
                .await?;
            }
        }
        // Rename the session last so an interrupted migration can resume.
        call(
            ws,
            "session.set_label",
            json!({"session_id":id,"label":label}),
        )
        .await?;
    }
    Ok(())
}

async fn real(b: &Boot) -> Result<&Ids> {
    let mut state = b.status.subscribe();
    let mut opened = b.opened.subscribe();
    opened.wait_for(|opened| *opened).await?;
    loop {
        state.wait_for(|s| matches!(s, Some(Ok(_)))).await?;
        let created = b
            .real
            .get_or_try_init(|| async {
                let (mut ws, _) = upstream(b, &hello()).await?;
                // Reuse this boot's session if its create reply was interrupted.
                let label = b.guest_label();
                let list = call(&mut ws, "session.list", json!({})).await?;
                let sessions = list["sessions"]
                    .as_array()
                    .context("missing guest sessions")?;
                let prior = sessions.iter().find(|s| s["label"] == label);
                let mut block = json!({"flavor":"com.superlogical.terminal.shell"});
                if b.name == "xnu" {
                    block["options"] = json!({"shell":"none","command":["/bin/sh","-i"]});
                }
                let layout = json!({"block":block});
                let session = if let Some(prior) = prior {
                    prior["session_id"]
                        .as_str()
                        .context("missing session")?
                        .to_owned()
                } else {
                    let created = call(
                        &mut ws,
                        "session.create",
                        json!({"label":label,"initial_windows":[{"window_label":label,"layout":layout}]}),
                    )
                    .await?;
                    created["session_id"]
                        .as_str()
                        .context("missing created session")?
                        .to_owned()
                };
                let mut reply = call(&mut ws, "session.attach", json!({"session_id":session})).await?;
                if reply["view"]["windows"].as_array().is_none_or(Vec::is_empty) {
                    call(&mut ws, "session.new_window", json!({"session_id":session,
                        "window_label":label,"layout":layout})).await?;
                    reply = call(&mut ws, "session.attach", json!({"session_id":session})).await?;
                }
                let window = &reply["view"]["windows"][0];
                Ok::<_, anyhow::Error>(Ids {
                    session,
                    window: window["window_id"]
                        .as_str()
                        .context("missing window")?
                        .to_owned(),
                    block: window["focused_block_id"]
                        .as_str()
                        .context("missing block")?
                        .to_owned(),
                    layer: window["layers"][0]["layer_id"]
                        .as_str()
                        .context("missing layer")?
                        .to_owned(),
                })
            })
            .await;
        match created {
            Ok(ids) => return Ok(ids),
            Err(e) => {
                b.status.send_replace(Some(Err(e.to_string())));
                tokio::time::sleep(Duration::from_secs(2)).await;
                b.retry();
            }
        }
    }
}
fn translate(v: &mut V, from: &Ids, to: &Ids) {
    match v {
        V::Object(fields) => {
            for (k, v) in fields {
                if k.ends_with("_id") || k.ends_with("_ids") || v.is_object() || v.is_array() {
                    translate(v, from, to)
                }
            }
        }
        V::Array(items) => {
            for v in items {
                translate(v, from, to)
            }
        }
        V::String(s) => {
            for (a, b) in [
                (&from.session, &to.session),
                (&from.window, &to.window),
                (&from.block, &to.block),
                (&from.layer, &to.layer),
            ] {
                if s == a {
                    s.clone_from(b);
                    break;
                }
            }
        }
        _ => {}
    }
}
impl Boot {
    async fn identity(&self, candidate: &str) -> Result<&String> {
        self.host
            .get_or_try_init(|| async {
                if let Some((owner,_)) = &self.guest.backend.branch_target {
                    return self.guest.backend.state.rex_host(&format!("branch:{owner}"), &uuid()).await;
                }
                let owner = format!("{}:{}", self.name, self.guest.key);
                self.guest.backend.state.rex_host(&owner, candidate).await
            })
            .await
    }
    fn discover(&self) {
        let guest = self.guest.clone();
        let status = self.status.clone();
        tokio::spawn(async move {
            let mut delay = Duration::from_secs(2);
            loop {
                let result =
                    match tokio::time::timeout(Duration::from_secs(600), guest.discover()).await {
                        Ok(result) => result.map_err(|e| e.to_string()),
                        Err(_) => Err("Rex did not answer within ten minutes".to_owned()),
                    };
                let retry = matches!(&result, Err(error) if error != terminal::SANDBOX_STOPPED)
                    && status.receiver_count() > 0;
                status.send_replace(Some(result));
                if !retry {
                    break;
                }
                tokio::time::sleep(delay).await;
                if !status.send_if_modified(|s| {
                    if matches!(s, Some(Err(_))) {
                        *s = None;
                        true
                    } else {
                        false
                    }
                }) {
                    break;
                }
                delay = (delay * 2).min(Duration::from_secs(30));
            }
        });
    }
    fn retry(&self) {
        if self.status.send_if_modified(|s| {
            if matches!(s, Some(Err(_))) {
                *s = None;
                true
            } else {
                false
            }
        }) {
            self.discover();
        }
    }
    fn stopped(&self) -> bool {
        matches!(&*self.status.borrow(), Some(Err(error)) if error == terminal::SANDBOX_STOPPED)
    }

    async fn wake(&self) -> Result<()> {
        self.guest.sandbox(true).await?;
        self.retry();
        Ok(())
    }

    fn guest_label(&self) -> String {
        match self.guest.machine.get() {
            Some(machine) => format!("{} {}", self.name, machine.name),
            None => self.name.clone(),
        }
    }
    fn label(&self) -> String {
        match &*self.status.borrow() {
            Some(Ok(_)) => self.guest_label(),
            Some(Err(e)) if e == terminal::SANDBOX_STOPPED => format!("{} stopped · open a new terminal or press Enter to start", self.name),
            Some(Err(e)) => format!("{}: {} — press Enter to retry", self.name, e),
            None => format!("Starting {}…", self.name),
        }
    }
    fn has_terminal_tickets(&self) -> bool {
        self.tickets.lock().unwrap().values().any(|time| time.elapsed() < Duration::from_secs(60))
    }

    fn ticket(&self) -> Result<String> {
        let mut tickets = self.tickets.lock().unwrap();
        tickets.retain(|_, t| t.elapsed() < Duration::from_secs(60));
        ensure!(tickets.len() < 64, "too many pending Rex tickets");
        let token = rand::random::<[u8; 16]>();
        tickets.insert(token, Instant::now());
        Ok(B64.encode(token))
    }
    fn view(&self, label: &str) -> V {
        let i = &self.ids;
        json!({"revision":1,"session_id":i.session,"label":self.guest_label(),"active_window_id":i.window,"windows":[{"window_id":i.window,"label":label,"focused_block_id":i.block,"layers":[{"layer_id":i.layer,"kind":"tiled","bounds":[0,0,1,1],"layout":{"rect":[0,0,1,1],"block_id":i.block},"blocks":[{"block_id":i.block,"label":self.guest_label(),"creator_name":"com.superlogical.terminal","flavor":"com.superlogical.terminal.shell","host_id":self.host.get()}]}]}]})
    }
    fn reply(&self, client: &str, method: &str, args: &V, focus_placeholder: bool) -> Result<V> {
        let label = self.label();
        let i = &self.ids;
        let session = json!({"session_id":i.session,"label":self.guest_label()});
        if focus_placeholder {
            // The placeholder has one tab and one pane. A saved window or
            // block ID can still be present while the new view is being applied.
            return Ok(json!({"revision":self.view(&label)["revision"]}));
        }
        let stopped_terminal = self.stopped() && method == "data.connect";
        if !stopped_terminal {
            ensure!(
                args["session_id"].is_null() || args["session_id"] == i.session,
                "guest session is not ready"
            );
            ensure!(
                args["block_id"].is_null() || args["block_id"] == i.block,
                "guest block is not ready"
            );
        }
        let view = self.view(&label);
        if matches!(
            method,
            "session.attach" | "session.bootstrap" | "data.connect"
        ) {
            self.opened.send_replace(true);
        }
        Ok(match method {
            "session.create" => {
                self.opened.send_replace(true);
                json!({"session_id":i.session,"initial_windows":[{"window_id":i.window,"block_ids":[i.block],"revision":1}]})
            }
            "server.whoami" => {
                json!({"account":self.name,"principal":{"kind":"ssh","transport":"ssh","display":self.name}})
            }
            "block_creator.list" => {
                json!({"creators":[{"name":"com.superlogical.terminal","title":"Terminal","description":"Guest console","host_id":self.host.get(),"api":{"methods":{},"events":{}},"flavors":[{"name":"shell","flavor":"com.superlogical.terminal.shell","title":"Shell","description":"Guest shell","options_schema":{"type":"object"}}]}]})
            }
            "client.keymap" => {
                json!({"bindings":[],"diagnostics":[],"actions":[],"config":{"path":"","exists":false,"generation":1,"instance_id":self.instance,"hash":"unkernel-boot"}})
            }
            "server.status" => discovery(self),
            "server.version" => json!({"version":"1.0.1","api_revision":31}),
            "session.list" | "session.attach_all" => json!({"sessions":[session]}),
            "session.attach" => json!({"client_id":client,"view":view}),
            "session.view" => view,
            "session.bootstrap" => {
                let mut result = json!({"client_id":client,"server_status":discovery(self),"attach_all":{"sessions":[session]},"selected_session":{"session":session,"view":view}});
                let selected = json!({"session":session,"view":view});
                let show = if let Some(ids) = args["attach_session_ids"].as_array().filter(|_| !self.stopped()) {
                    result["selected_session"] = V::Null;
                    let attach = ids.iter().any(|id| *id == i.session);
                    result["attached_sessions"] =
                        if attach { json!([selected]) } else { json!([]) };
                    attach
                } else {
                    true
                };
                if show
                    && args["data_tickets"].as_array().is_some_and(|a| {
                        a.iter().any(|r| {
                            r["creator_name"] == "com.superlogical.terminal"
                                && r["data_ref_id"] == "terminal"
                        })
                    })
                {
                    result["data_tickets"] = json!([{"session_id":i.session,"block_id":i.block,"data_ref_id":"terminal","subprotocol":DATA,"ticket":self.ticket()?,"expires_in_ms":60000}]);
                }
                result
            }
            "session.own_block" => json!({"blocks":[{"block_id":i.block,"owner":client}]}),
            "data.connect" => {
                ensure!(
                    (stopped_terminal || (args["session_id"] == i.session && args["block_id"] == i.block))
                        && args["data_ref_id"] == "terminal"
                        && (args["subprotocol"].is_null() || args["subprotocol"] == DATA),
                    "invalid terminal"
                );
                json!({"ticket":self.ticket()?,"expires_in_ms":60000})
            }
            "block.method" if args["method"] == "write" => {
                if matches!(args["args"]["data"].as_str(), Some("\r" | "\n" | "\r\n")) {
                    self.retry();
                }
                json!({})
            }
            "block.method" if args["method"] == "resize" => json!({}),
            "block.method" => match args["method"].as_str() {
                Some("title") => json!({"title":self.guest_label()}),
                Some("pwd") => json!({}),
                Some("process") => json!({"last_exit":null}),
                Some("program_status" | "program_resume_records") => json!({"records":[]}),
                Some("ports") => json!({"status":"unsupported","ports":[],"processes":[]}),
                Some("input_mode") => json!({"echo":false,"canonical":false,"signals":false}),
                Some("modes") => json!({"screen":"primary","modes":[]}),
                Some("size") => {
                    json!({"columns":80,"rows":24,"cell_width_px":0,"cell_height_px":0,"owner":null,"desired":[]})
                }
                _ => bail!("guest terminal operation is unavailable during boot"),
            },
            "block.event" => json!({}),
            "hosts.list" => json!({"hosts":[]}),
            _ => bail!(
                "{} is booting; {method} will be available when ready",
                self.name
            ),
        })
    }
}
fn wake_request(method: &str, payload: &V) -> bool {
    match method {
        "session.create" | "session.new_window" => true,
        "client.key" | "client.key.forward" => {
            payload["key"] == "enter" || payload["key"]["key"] == "enter"
        }
        "block.event" => payload["event"]["type"] == "key"
            && payload["event"]["payload"]["key"] == "enter",
        "block.method" if payload["method"] == "input" => payload["args"]["parts"]
            .as_array()
            .is_some_and(|parts| parts.iter().any(|part| part["key"] == "enter")),
        "com.superlogical.terminal.write" => enter(payload),
        "block.method" if payload["method"] == "write" => enter(payload),
        _ => false,
    }
}

fn enter(payload: &V) -> bool {
    matches!(payload["args"]["data"].as_str(), Some("\r" | "\n" | "\r\n"))
}

async fn control(b: &Boot, mut ws: Ws, alias_only: bool) -> Result<()> {
    let mut h = recv(&mut ws).await?;
    ensure!(
        h["type"] == "hello" && h["protocol_version"].as_u64().unwrap_or(1) == 1,
        "invalid Rex hello"
    );
    // Bootstrap reconnect tokens belong only to this SSH key and guest.
    let prior = h["reconnect_token"]
        .as_str()
        .and_then(|token| b.clients.lock().unwrap().remove(token).map(|(id, _)| id));
    // Control and data use separate guest dials. Resuming a guest-side
    // client can restore its old data secret even though the desktop opened
    // a new data connection. Keep the gateway token local and attach the
    // saved sessions under a fresh guest control client.
    h.as_object_mut().unwrap().remove("reconnect_token");
    // A new control connection after handoff starts directly on the guest.
    let ready_without_tab = matches!(&*b.status.borrow(), Some(Ok(_))) && !*b.opened.borrow();
    if alias_only || ready_without_tab || b.real.get().is_some() {
        let connect = async {
            let mut guest = b.guest.websocket("control", CONTROL).await?;
            send(&mut guest, &h).await?;
            let welcome = recv(&mut guest).await?;
            Ok::<_, anyhow::Error>((guest, welcome))
        };
        if let Ok(Ok((mut guest, welcome))) =
            tokio::time::timeout(Duration::from_millis(350), connect).await
        {
            if welcome["type"] == "welcome" {
                send(&mut ws, &welcome).await?;
                // A previous discovery may refer to an empty or restarted
                // Rex server. Verify the sessions on this actual connection.
                let sessions = call(&mut guest, "session.list", json!({})).await?;
                if sessions["sessions"].as_array().is_some_and(Vec::is_empty) {
                    b.opened.send_replace(true);
                    real(b).await?;
                }
                return controls(&mut ws, &mut guest, b, None).await;
            }
        }
        b.cold.store(true, Ordering::Release);
    }
    let client = prior.unwrap_or_else(|| format!("client:{}", uuid()));
    let token = B64.encode(rand::random::<[u8; 16]>());
    {
        let mut clients = b.clients.lock().unwrap();
        clients.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(600));
        ensure!(clients.len() < 512, "too many pending Rex clients");
        clients.insert(token.clone(), (client.clone(), Instant::now()));
    }
    let revision = h["api_revision"].as_u64().unwrap_or(0).min(31);
    ensure!(
        h["api_min_revision"].as_u64().unwrap_or(0) <= revision,
        "no compatible Rex API revision"
    );
    send(&mut ws,&json!({"type":"welcome","protocol":CONTROL,"limits":{"max_message_bytes":1048576},"client":{"id":client,"reconnect_token":token},"api_revision":revision,"api_server_revision":31})).await?;
    let mut updates = b.status.subscribe();
    let mut own = false;
    let mut attached = false;
    let mut scope = None;
    let connect = async {
        let ids = real(b).await?;
        let up = upstream(b, &h).await?;
        Ok::<_, anyhow::Error>((ids, up))
    };
    tokio::pin!(connect);
    let (log_tx, mut log_rx) = tokio::sync::mpsc::channel(16);
    let boot_log = async {
        loop {
            if let Some(machine) = b.guest.machine.get() {
                terminal::boot_output(machine.worker.clone(), machine.id.clone(), log_tx).await;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        std::future::pending::<()>().await
    };
    tokio::pin!(boot_log);
    let mut deferred = None;
    let (ids, (mut guest, real_client)) = loop {
        tokio::select! {
            v=recv(&mut ws)=>{
                let v=v?;ensure!(v["type"]=="request","expected Rex request");let method=v["method"].as_str().unwrap_or("");let a=&v["payload"];
                // A client may reconnect with a real session ID, or resolve a
                // target before attaching any window. Both need the guest.
                let mut resp=json!({"type":"response","id":v["id"]});
                let stopped = b.stopped();
                let focus_placeholder = matches!(method, "session.focus_window" | "session.focus_block")
                    && (a["session_id"] == b.ids.session || (attached && stopped));
                let activate_saved_tab = attached && focus_placeholder && method == "session.focus_window";
                if stopped && (activate_saved_tab || wake_request(method, a)) {
                    if let Err(error) = b.wake().await {
                        resp["error"]=json!({"code":"unavailable","status":503,"message":error.to_string()});
                        send(&mut ws,&resp).await?;
                        continue;
                    }
                    if !matches!(method, "session.create" | "session.new_window") {
                        resp["payload"] = if activate_saved_tab {
                            b.reply(&client, method, a, true)?
                        } else {
                            json!({})
                        };
                        send(&mut ws,&resp).await?;
                        continue;
                    }
                }
                let ready = matches!(&*b.status.borrow(), Some(Ok(_)));
                if !focus_placeholder && !b.stopped() && (b.ids.needs_guest(method, a) || method == "session.new_window" || (ready && matches!(method, "session.attach_all" | "session.bootstrap"))) {
                    b.opened.send_replace(true);
                    deferred = Some(v);
                    break connect.await?;
                }
                if matches!(method, "session.create" | "session.bootstrap" | "session.attach_all")
                    && let Err(error) = b.guest.sandbox(false).await
                    && error.to_string() != terminal::SANDBOX_STOPPED
                {
                    return Err(error);
                }
                match b.reply(&client,method,a,focus_placeholder){ Ok(payload)=>{
                    attached|=matches!(method,"session.bootstrap"|"session.attach");
                    own|=method=="session.own_block";
                    if matches!(method,"session.bootstrap"|"session.attach_all"){scope=Some(a["event_scope"].as_str().unwrap_or("session").to_owned());}
                    resp["payload"]=payload;
                },Err(e)=>resp["error"]=json!({"code":"unavailable","status":503,"message":e.to_string()})}
                send(&mut ws,&resp).await?;
            }
            _ = &mut boot_log => unreachable!(),
            Some(line) = log_rx.recv(), if attached => {
                label_event(&mut ws, &b.ids, &format!("{} · {line}", b.name)).await?;
            }
            changed=updates.changed()=> {
                changed?;
                if attached { label_event(&mut ws,&b.ids,&b.label()).await?; }
            }
            result=&mut connect=>break result?,
        }
    };
    if let Some(scope) = scope {
        call(
            &mut guest,
            "session.attach_all",
            json!({"event_scope":scope}),
        )
        .await?;
    }
    if attached || own {
        call(
            &mut guest,
            "session.attach",
            json!({"session_id":ids.session}),
        )
        .await?;
    }
    if own {
        call(
            &mut guest,
            "session.own_block",
            json!({"session_id":ids.session}),
        )
        .await?;
    }
    if attached {
        let label = b.guest_label();
        send(&mut ws, &json!({"type":"event","payload":{"type":"session_event","payload":{"session_id":b.ids.session,"event":{"type":"session_label_changed","payload":{"label":label}}}}})).await?;
        label_event(&mut ws, &b.ids, &label).await?;
    }
    if let Some(mut request) = deferred {
        b.ids.route_request(&mut request, ids);
        rewrite_field(
            &mut request,
            &["client_id", "owner", "owner_client_id"],
            &client,
            &real_client,
        );
        send(&mut guest, &request).await?;
    }
    controls(&mut ws, &mut guest, b, Some((&client, &real_client))).await
}
async fn label_event(ws: &mut Ws, ids: &Ids, label: &str) -> Result<()> {
    send(ws,&json!({"type":"event","payload":{"type":"session_event","payload":{"session_id":ids.session,"event":{"type":"window_label_changed","payload":{"window_id":ids.window,"label":label}}}}})).await
}
fn rewrite_field(value: &mut V, names: &[&str], from: &str, to: &str) {
    match value {
        V::Object(fields) => {
            for (key, value) in fields {
                if names.contains(&key.as_str()) && value.as_str() == Some(from) {
                    *value = json!(to);
                } else {
                    rewrite_field(value, names, from, to);
                }
            }
        }
        V::Array(items) => {
            for item in items {
                rewrite_field(item, names, from, to)
            }
        }
        _ => {}
    }
}
async fn controls(
    ws: &mut Ws,
    guest: &mut Ws,
    b: &Boot,
    client: Option<(&str, &str)>,
) -> Result<()> {
    let status = status(b).await?;
    let host = status["host_id"]
        .as_str()
        .context("missing guest identity")?;
    let canonical = b.host.get().context("missing proxy identity")?;
    loop {
        tokio::select! {
            v=recv(ws)=>{
                let mut v=v?;
                if b.real.get().is_none() && b.ids.referenced(&v["payload"]) {
                    b.opened.send_replace(true);
                    real(b).await?;
                }
                if let Some(ids)=b.real.get(){b.ids.route_request(&mut v,ids);}
                rewrite_field(&mut v,&["host_id"],canonical,host);
                if let Some((local,real))=client{rewrite_field(&mut v,&["client_id","owner","owner_client_id"],local,real); }
                send(guest,&v).await?
            }
            v=recv(guest)=>{
                let mut v=v?;
                if let Some(ids)=b.real.get(){translate(&mut v,ids,&b.ids);}
                rewrite_field(&mut v,&["host_id"],host,canonical);
                if let Some((local,real))=client{rewrite_field(&mut v,&["client_id","owner","owner_client_id"],real,local); }
                send(ws,&v).await?
            }
        }
    }
}
async fn data_stream(b: &Boot, mut ws: Ws) -> Result<()> {
    let first = ws.next().await.context("missing terminal ticket")??;
    let bytes = first.clone().into_data();
    let local = bytes.len() == 17
        && bytes[0] == 1
        && b.tickets
            .lock()
            .unwrap()
            .remove(<&[u8; 16]>::try_from(&bytes[1..]).unwrap())
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60));
    let mut control = None;
    let mut guest;
    if local {
        // Keep the terminal tab alive. Its window title carries the boot status.
        // The guest snapshot must be the first terminal payload the client sees.
        let mut welcome = vec![0; 32];
        welcome[0] = 0x81;
        welcome[24..].copy_from_slice(&rand::random::<u64>().to_le_bytes());
        ws.send(Message::Binary(welcome.into())).await?;
        let connect = async {
            let ids = real(b).await?;
            let (mut ctrl, _) = upstream(b, &hello()).await?;
            call(
                &mut ctrl,
                "session.attach",
                json!({"session_id":ids.session}),
            )
            .await?;
            let ticket=call(&mut ctrl,"data.connect",json!({"session_id":ids.session,"block_id":ids.block,"data_ref_id":"terminal","subprotocol":DATA})).await?;
            let mut hello = vec![1];
            hello.extend(B64.decode(ticket["ticket"].as_str().context("missing ticket")?)?);
            let mut g = b.guest.websocket("data", DATA).await?;
            g.send(Message::Binary(hello.into())).await?;
            let frame = g.next().await.context("guest disconnected")??.into_data();
            ensure!(
                frame.len() == 32 && frame[0] == 0x81,
                "guest rejected terminal"
            );
            Ok::<_, anyhow::Error>((ctrl, g))
        };
        tokio::pin!(connect);
        loop {
            tokio::select! {
                v=ws.next()=>match v.transpose()?{None|Some(Message::Close(_))=>return Ok(()),_=>{}},
                r=&mut connect=>{let(c,g)=r?;control=Some(c);guest=g;break}
            }
        }
    } else {
        // A guest ticket already proves control discovery succeeded. The
        // separate SSH data channel must use it before its short expiry.
        guest = b.guest.websocket("data", DATA).await?;
        guest.send(first).await?;
    }
    let _control = control;
    loop {
        tokio::select! {
            v=ws.next()=>match v.transpose()?{Some(m)=>guest.send(m).await?,None=>break},
            v=guest.next()=>match v.transpose()?{Some(m)=>ws.send(m).await?,None=>break}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn migration_preserves_custom_labels_and_reserves_unique_word_names() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let state = super::super::State::open(&temp.path().join("state.db")).await?;
        let labels = [
            "alpine 1234abcd",
            "alpine quiet-fox",
            "alpine quiet-fox",
            "alpine quiet-fox (2)",
            "alpine amber-badger",
            "alpine 4567abcd",
            "debian 1234abcd",
            "custom",
        ];
        let sessions: Vec<_> = labels
            .iter()
            .enumerate()
            .map(|(i, label)| json!({"session_id":i.to_string(),"label":label}))
            .collect();
        let next = migration_labels(&state, &sessions, "alpine", labels[1]).await?;
        assert_eq!(
            next,
            migration_labels(&state, &sessions, "alpine", labels[1]).await?
        );
        let mut used = HashSet::new();
        for (i, label) in next.iter().enumerate() {
            assert_eq!(label.is_some(), matches!(i, 0 | 2 | 3 | 5));
            assert!(used.insert(label.as_deref().unwrap_or(labels[i])));
            if let Some(label) = label {
                assert!(
                    label
                        .bytes()
                        .all(|c| c == b' ' || c == b'-' || c.is_ascii_lowercase())
                );
            }
        }
        Ok(())
    }

    #[test]
    fn reconnect_does_not_count_as_an_explicit_wake() {
        for method in ["session.attach", "session.bootstrap", "session.list", "data.connect"] {
            assert!(!wake_request(method, &json!({})));
        }
        assert!(wake_request("session.new_window", &json!({})));
        assert!(wake_request("client.key", &json!({"key":{"key":"enter"}})));
        assert!(wake_request("block.method", &json!({"method":"write","args":{"data":"\r"}})));
        assert!(!wake_request("block.method", &json!({"method":"resize","args":{}})));
    }

    #[test]
    fn reconnect_preserves_boot_ids_only_for_the_same_key_and_guest() {
        let ids = Ids::for_owner("debian", "key-one");
        let request = json!({"scope":{"session":ids.session},"queries":[ids.block]});
        assert!(Ids::for_owner("debian", "key-one").referenced(&request));
        assert!(!Ids::for_owner("debian", "key-two").referenced(&request));
        assert!(!Ids::for_owner("alpine", "key-one").referenced(&request));
    }

    #[test]
    fn resolve_before_attach_and_reconnect_with_guest_ids() {
        let boot = Ids::for_owner("alpine", "key");
        let guest = Ids::for_owner("debian", "key");
        let mut query = json!({"method":"target.resolve","payload":{"kinds":["block"],
            "queries":[boot.block],"scope":{"session":boot.session,"window":boot.window}}});
        boot.route_request(&mut query, &guest);
        assert_eq!(query["payload"]["queries"][0], guest.block);
        assert_eq!(query["payload"]["scope"]["session"], guest.session);
        assert_eq!(query["payload"]["scope"]["window"], guest.window);
        assert_eq!(query["payload"]["context"]["session_id"], guest.session);
        let mut other = json!({"method":"target.resolve","payload":{"queries":["block:another"]}});
        boot.route_request(&mut other, &guest);
        assert!(other["payload"]["context"].is_null());
        let mut layout = json!({"initial_windows":[{"layout":{"block":{"flavor":"com.superlogical.terminal.shell"}}}]});
        assert!(!boot.needs_guest("session.create", &layout));
        layout["initial_windows"][0]["layout"]["block"]["options"] = json!({"command":"/bin/sh"});
        assert!(boot.needs_guest("session.create", &layout));
        assert!(boot.needs_guest("target.resolve", &json!({})));
        assert!(boot.needs_guest("session.attach", &json!({"session_id":guest.session})));
        assert!(boot.needs_guest("block.method", &json!({"block_id":guest.block})));
        assert!(!boot.needs_guest("session.bootstrap", &json!({})));
        assert!(!boot.needs_guest("session.attach", &json!({"session_id":boot.session})));
    }
}
