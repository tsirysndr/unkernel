// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::Backend;
use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use russh::{Channel, ChannelMsg, server::Msg};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

pub(super) const SANDBOX_STOPPED: &str = "sandbox stopped; start it from the dashboard or an interactive SSH login";

pub fn size(w: u32, h: u32) -> (u16, u16) {
    let rows = if h == 0 { 24 } else { h.min(65535) as u16 };
    let cols = if w == 0 { 80 } else { w.min(65535) as u16 };
    (rows, cols)
}
pub(super) fn notice(mut message: &str, color: bool) -> String {
    if !color {
        return message.to_owned();
    }
    const BASE: &str = "https://discord.gg/";
    let mut output = String::new();
    while let Some((before, after)) = message.split_once(BASE) {
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(after.len());
        output.push_str(before);
        if end == 0 {
            output.push_str(BASE);
        } else {
            output.push_str("\x1b[38;5;50m");
            output.push_str(BASE);
            output.push_str(&after[..end]);
            output.push_str("\x1b[39m");
        }
        message = &after[end..];
    }
    output.push_str(message);
    output
}

#[derive(Debug)]
pub(super) struct ClaimError {
    pub reason: &'static str,
    hint: &'static str,
    status: u16,
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "machine API returned HTTP {}: {}",
            self.status, self.hint
        )
    }
}
impl std::error::Error for ClaimError {}

impl Backend {
    pub(super) fn owner_key(&self, key: &str) -> String {
        if let Some((owner, _)) = &self.branch_target { return owner.clone(); }
        if let Some(owner) = &self.tab { return owner.clone(); }
        match &self.guest_scope {
            Some(guest) => format!(
                "{:x}",
                Sha256::digest(format!("unkernel:ssh:{guest}:{key}"))
            ),
            None => key.to_owned(),
        }
    }

    // A deleted sandbox retains its SSH account and private disk, with a NULL
    // machine state. A missing account is a legitimate first Rex connection.
    fn check_automatic_claim(&self, owner: &str, stopped: bool) -> Result<Option<String>> {
        let url = self.api.join(&format!("/v1/ssh-machines/{owner}"))?;
        let mut response = self
            .http
            .get(url.as_str())
            .header("Authorization", format!("Bearer {}", self.token))
            .call()?;
        if response.status() == 404 {
            ensure!(self.branch_target.is_none(), "sandbox deleted");
            ensure!(!stopped, "{SANDBOX_STOPPED}");
            return Ok(None);
        }
        ensure!(response.status().is_success(), "machine status unavailable");
        let usage: serde_json::Value = response.body_mut().read_json()?;
        match usage.get("state") {
            Some(serde_json::Value::Null) => {
                bail!("sandbox deleted; open an interactive SSH login to create it again")
            }
            Some(state) if state.is_string() => {
                if let Some((_, instance)) = &self.branch_target {
                    ensure!(usage["id"].as_str() == Some(instance), "sandbox branch changed");
                }
                ensure!(!stopped || state == "running", "{SANDBOX_STOPPED}");
                Ok(if state == "running" && usage["remaining_seconds"].as_u64().is_some_and(|n| n > 0) {
                    usage["id"].as_str().map(str::to_owned)
                } else {
                    None
                })
            }
            _ => bail!("machine status unavailable"),
        }
    }

    pub(super) async fn automatic_with_wake(
        self: &Arc<Self>, owner: &str, claim: bool, wake: bool,
    ) -> Result<String> {
        if let super::State::Remote(remote) = &self.state {
            let result: Result<String, String> = remote.call("automatic", serde_json::json!({
                "guest": self.quota["guest"], "owner": owner, "node": self.node_id, "claim": claim, "wake": wake,
                "instance": self.branch_target.as_ref().map(|(_, instance)| instance)
            })).await?;
            return result.map_err(anyhow::Error::msg);
        }
        let guard = self.state.sandbox_lock(owner).await?;
        let stopped = self.state.sandbox_stopped(owner).await?;
        let worker = self.clone();
        let owned = owner.to_owned();
        let (guard, id) = tokio::task::spawn_blocking(move || {
            let running = worker.check_automatic_claim(&owned, stopped && !wake)?;
            let id = match (claim, running) {
                (true, Some(id)) => id,
                (true, None) => worker.claim(&owned)?,
                (false, _) => String::new(),
            };
            Ok::<_, anyhow::Error>((guard, id))
        })
        .await??;
        if claim && wake && stopped {
            self.state.set_sandbox_stopped(owner, false).await?;
        }
        drop(guard);
        Ok(id)
    }

    async fn check_state(self: &Arc<Self>, key: &str) -> Result<()> {
        let api = self.clone();
        let url = api.api.join(&format!("/v1/ssh-machines/{key}"))?;
        tokio::task::spawn_blocking(move || {
            let mut response = api
                .http
                .get(url.as_str())
                .header("Authorization", format!("Bearer {}", api.token))
                .call()?;
            ensure!(response.status().is_success(), "machine status unavailable");
            let usage: serde_json::Value = response.body_mut().read_json()?;
            ensure!(
                usage["remaining_seconds"].as_i64() != Some(0),
                "resource limit reached: daily running time"
            );
            ensure!(usage["state"] == "running", "machine is no longer running");
            Ok(())
        })
        .await?
    }
    pub(super) fn claim(&self, key: &str) -> Result<String> {
        let url = self.api.join(&format!("/v1/ssh-machines/{key}"))?;
        let mut request = self
            .http
            .put(url.as_str())
            .header("Authorization", format!("Bearer {}", self.token));
        if let Some((_, instance)) = &self.branch_target { request = request.header("x-unkernel-instance",instance); }
        if let Some(id) = &self.node_id {
            request = request.header("x-unkernel-node", id);
        }
        let mut reply = request
            .send_json(&self.quota)
            .map_err(super::worker_error)?;
        let status = reply.status();
        if !status.is_success() {
            let (reason, hint) = match status.as_u16() {
                401 | 403 => (
                    "api_access_denied",
                    "check that UNKERNEL_API_TOKEN matches the running machine API token",
                ),
                404 => (
                    "ssh_api_missing",
                    "check the gateway API address and run unkernel serve from a release with SSH machine support",
                ),
                _ => {
                    if let Ok(body) = reply.body_mut().read_json::<serde_json::Value>() {
                        if let Some(message) = body["error"].as_str() {
                            bail!("{message}");
                        }
                    }
                    ("api_request_failed", "SSH machine request failed")
                }
            };
            return Err(ClaimError {
                reason,
                hint,
                status: status.as_u16(),
            }
            .into());
        }
        let body: serde_json::Value = reply
            .body_mut()
            .read_json()
            .context("expected a JSON response from the SSH machine API")?;
        Ok(body["id"]
            .as_str()
            .context("machine API omitted ID")?
            .into())
    }
}
// Older BSD guest disks offer a fresh login PTY for each connection. Switch
// only that PTY to raw mode and consume its login dialogue before relaying Rex.
async fn login_rex<S>(
    ws: &mut tokio_tungstenite::WebSocketStream<S>,
    user: &str,
    operation: &str,
) -> Result<Vec<u8>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let subcommand = match operation {
        "status" => "autostart-status",
        "dial" => "dial-stdio",
        _ => bail!("unknown Rex operation"),
    };
    let command = format!(
        "exec /bin/sh -c 'stty raw -echo || exit 1; printf \"\\036REX\\037\"; exec /usr/local/bin/rex __internal {subcommand} 2>/dev/null'\r"
    );
    login_command(ws, user, &command, b"\x1eREX\x1f").await
}

pub(super) async fn login_command<S>(
    ws: &mut tokio_tungstenite::WebSocketStream<S>, user: &str, command: &str, mark: &[u8],
) -> Result<Vec<u8>>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut tail = Vec::new();
    let mut phase = 0;
    loop {
        match ws.next().await.transpose()? {
            Some(Message::Binary(bytes)) => tail.extend_from_slice(&bytes),
            Some(Message::Text(error)) => bail!("guest login: {error}"),
            Some(Message::Close(_)) | None => bail!("guest login closed before the command started"),
            _ => continue,
        }
        match phase {
            0 if tail.ends_with(b"login: ") || tail.ends_with(b"login:") => {
                ws.send(Message::Binary(format!("{user}\r").into_bytes().into()))
                    .await?;
                tail.clear();
                phase = 1;
            }
            0 | 1 if [b"$ ".as_slice(), b"% ", b"# ", b"#\x1b[00m ", "⇒ ".as_bytes(), "❯ ".as_bytes(), b"\x1b[?2004h"]
                .iter()
                .any(|p| tail.windows(p.len()).any(|w| w == *p)) =>
            {
                ws.send(Message::Binary(command.as_bytes().to_vec().into()))
                    .await?;
                tail.clear();
                phase = 2;
            }
            2 => {
                if let Some(i) = tail.windows(mark.len()).position(|w| w == mark) {
                    return Ok(tail.split_off(i + mark.len()));
                }
            }
            _ => {}
        }
        if tail.len() > 8192 {
            tail.drain(..tail.len() - 256);
        }
    }
}

// Internal byte streams run the same authenticated worker placement and lease
// checks as an SSH Rex channel. Only SSH channels carry PTY events.
pub(super) struct RexMachine {
    pub name: String,
    pub worker: Arc<Backend>,
    pub id: String,
}

pub(super) async fn boot_output(worker: Arc<Backend>, id: String, lines: tokio::sync::mpsc::Sender<String>) {
    // Start at the current end. Reconnecting to a warm sandbox must never
    // replay an earlier serial login. Match the run as well as the byte offset.
    let mut cursor = None;
    let mut partial = Vec::new();
    loop {
        let worker = worker.clone();
        let id = id.clone();
        let read = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut url = worker.api.join(&format!("/v1/machines/{id}/logs"))?;
            if let Some((run, offset)) = cursor {
                url.query_pairs_mut().append_pair("run", &format!("{run}"))
                    .append_pair("offset", &format!("{offset}")).append_pair("follow", "true");
            }
            let mut response = worker.http.get(url.as_str())
                .header("Authorization", format!("Bearer {}", worker.token)).call()?;
            ensure!(response.status().is_success(), "boot log unavailable");
            let header = |key: &str| -> Result<u64> {
                Ok(response.headers().get(key).context("missing boot log cursor")?.to_str()?.parse()?)
            };
            Ok((header("x-log-run")?, header("x-log-offset")?, response.body_mut().read_to_vec()?))
        }).await;
        let Ok(Ok((run, start, bytes))) = read else { return };
        let previous = cursor.replace((run, start + bytes.len() as u64));
        if previous != Some((run, start)) {
            partial.clear();
            continue;
        }
        for byte in bytes {
            if matches!(byte, b'\r' | b'\n') {
                if partial.is_empty() { continue; }
                let line = String::from_utf8_lossy(&partial).into_owned();
                partial.clear();
                if lines.send(line).await.is_err() { return; }
            } else if byte.is_ascii_graphic() || byte == b' ' {
                if partial.len() < 256 { partial.push(byte); }
            }
        }
    }
}

pub(super) enum Transport<'a> {
    Ssh(&'a mut Channel<Msg>),
    Rex(
        tokio::io::DuplexStream,
        &'a tokio::sync::OnceCell<RexMachine>,
    ),
}
impl Transport<'_> {
    async fn data_bytes(&mut self, data: impl AsRef<[u8]>) -> Result<()> {
        match self {
            Self::Ssh(ch) => ch.data_bytes(data.as_ref().to_vec()).await?,
            Self::Rex(stream, _) => {
                tokio::io::AsyncWriteExt::write_all(stream, data.as_ref()).await?
            }
        }
        Ok(())
    }
    async fn wait(&mut self) -> Result<Option<ChannelMsg>> {
        match self {
            Self::Ssh(ch) => Ok(ch.wait().await),
            Self::Rex(stream, _) => {
                let mut buffer = [0; 16384];
                let n = tokio::io::AsyncReadExt::read(stream, &mut buffer).await?;
                Ok((n > 0).then(|| ChannelMsg::Data {
                    data: buffer[..n].to_vec().into(),
                }))
            }
        }
    }
}
pub(super) async fn claim_guest(
    backend: Arc<Backend>,
    key: &str,
    public_key: &str,
    trace: &super::Connection,
    mut ch: Option<&mut Transport<'_>>,
    wake: bool,
) -> Result<(Arc<Backend>, String, String)> {
    let owner = backend.owner_key(key);
    let automatic = ch.is_none();
    let router = backend;
    let mut backend = if router.branch_target.is_some() { router.clone() } else { router.place(&owner, key).await? };
    if let Some(guest) = &backend.guest_scope
        && matches!(backend.state, super::State::Local(_))
    {
        sqlx::query(
            "INSERT OR IGNORE INTO ssh_guest_owners(owner,fingerprint,guest) VALUES(?,?,?)",
        )
        .bind(&owner)
        .bind(key)
        .bind(guest)
        .execute(backend.state.db()?)
        .await?;
    }
    async fn claim(backend: Arc<Backend>, owner: String, automatic: bool, wake: bool) -> Result<String> {
        if automatic {
            return backend.automatic_with_wake(&owner, true, wake).await;
        }
        tokio::task::spawn_blocking(move || backend.claim(&owner)).await?
    }
    let id = match claim(backend.clone(), owner.clone(), automatic, wake).await {
        Ok(id) => id,
        Err(e)
            if backend.branch_target.is_none() && backend.node_id.is_some()
                && !router.is_pinned_profile()
                && matches!(
                    e.to_string().as_str(),
                    "resource limit reached: vCPUs"
                        | "resource limit reached: memory"
                        | "resource limit reached: disk space"
                        | "machine placement is changing; reconnect to its gateway"
                ) =>
        {
            if let Some(ch) = ch.as_deref_mut() {
                ch.data_bytes(b"unkernel: checking another worker for your guest\r\n".to_vec())
                    .await?;
            }
            let origin = backend.node_id.clone().context("missing source worker")?;
            let moving = router.overflow(&owner, &origin);
            tokio::pin!(moving);
            backend = loop {
                tokio::select! {
                    result=&mut moving=>break result?,
                    _=tokio::time::sleep(Duration::from_secs(30)), if ch.is_some()=>ch.as_deref_mut().unwrap().data_bytes(b"unkernel: moving your stopped guest; waiting for its private disk\r\n".to_vec()).await?,
                }
            };
            claim(backend.clone(), owner.clone(), automatic, wake).await?
        }
        Err(e)
            if matches!(
                e.to_string().as_str(),
                "resource limit reached: vCPUs"
                    | "resource limit reached: memory"
                    | "resource limit reached: disk space"
            ) =>
        {
            bail!(
                "{e}. The only configured worker has insufficient capacity for this guest. Please try again later."
            )
        }
        Err(e) => return Err(e),
    };
    trace.assigned(key, public_key, &id).await;
    Ok((backend, owner, id))
}

pub(super) async fn forward(
    mut channel: Channel<Msg>,
    reply: russh::server::ChannelOpenHandle,
    port: u16,
    backend: Arc<Backend>,
    key: &str,
    public_key: &str,
    trace: &super::Connection,
) -> Result<()> {
    let (backend, _, id) = claim_guest(backend, key, public_key, trace, None, false).await?;
    let mut url = backend.api.join(&format!("/v1/machines/{id}/tcp/{port}"))?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .unwrap();
    let mut request = url.as_str().into_client_request()?;
    request.headers_mut().insert(
        "Authorization",
        format!("Bearer {}", backend.token).parse()?,
    );
    let mut ws = tokio::time::timeout(Duration::from_secs(30), async {
        let (mut ws, _) = connect_async(request).await?;
        ensure!(
            matches!(ws.next().await.transpose()?, Some(Message::Text(msg)) if msg == "ready"),
            "guest loopback connection failed"
        );
        Ok::<_, anyhow::Error>(ws)
    })
    .await??;
    reply.accept().await;
    let (mut sent_eof, mut got_eof) = (false, false);
    while !(sent_eof && got_eof) {
        tokio::select! {
            msg = channel.wait() => match msg {
                Some(ChannelMsg::Data { data }) => ws.send(Message::Binary(data)).await?,
                Some(ChannelMsg::Eof) if !sent_eof => {
                    ws.send(Message::Text("eof".into())).await?;
                    sent_eof = true;
                }
                Some(ChannelMsg::Close) | None => break,
                _ => {}
            },
            msg = ws.next() => match msg.transpose()? {
                Some(Message::Binary(bytes)) => channel.data_bytes(bytes).await?,
                Some(Message::Text(text)) if text == "eof" => {
                    channel.eof().await?;
                    got_eof = true;
                }
                Some(Message::Close(_) | Message::Text(_)) | None => break,
                _ => {}
            }
        }
    }
    channel.close().await?;
    Ok(())
}

pub(super) async fn run(
    mut ch: Transport<'_>,
    backend: Arc<Backend>,
    key: &str,
    public_key: &str,
    (rows, cols): (u16, u16),
    color_terminal: bool,
    trace: &super::Connection,
    operation: Option<&str>,
) -> Result<u32> {
    let (backend, owner, id) = claim_guest(
        backend,
        key,
        public_key,
        trace,
        if operation.is_none() {
            Some(&mut ch)
        } else {
            None
        },
        false,
    )
    .await?;
    if let Transport::Rex(_, machine) = &ch {
        machine
            .get_or_try_init(|| async {
                let name = backend.state.rex_name(&id).await?;
                Ok::<_, anyhow::Error>(RexMachine { name, worker: backend.clone(), id: id.clone() })
            })
            .await?;
    }
    let login_user = match (operation, backend.quota["guest"].as_str()) {
        (Some(_), Some("freebsd")) => Some("unkernel"),
        (Some(_), Some("xnu")) => Some("mac"),
        _ => None,
    };
    let terminal_endpoint = format!("/v1/machines/{id}/terminals?rows={rows}&cols={cols}");
    let rex_endpoint = operation.map(|op| format!("/v1/machines/{id}/rex/{op}"));
    let mut legacy_login = false;
    // The worker and the guest's PTY service start after the machine is admitted.
    // An emulated guest can take several minutes to start its Rex listener.
    // On the smaller workers a cold BSD boot can spend several minutes
    // compiling the SMP kernel and checking its private root filesystem.
    let slow_boot = matches!(backend.quota["guest"].as_str(), Some("freebsd" | "openbsd" | "netbsd"));
    let readiness_timeout = Duration::from_secs(if operation.is_some() || slow_boot { 600 } else { 180 });
    let progress_writer = match &ch {
        Transport::Ssh(channel) if operation.is_none() => Some(channel.make_writer()),
        _ => None,
    };
    let progress = async {
        if let Some(mut writer) = progress_writer {
            use tokio::io::AsyncWriteExt;
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            let print = async {
                while let Some(line) = rx.recv().await {
                    if writer.write_all(format!("{line}\r\n").as_bytes()).await.is_err() { break; }
                }
            };
            tokio::join!(boot_output(backend.clone(), id.clone(), tx), print);
        }
        std::future::pending::<()>().await
    };
    let ready = tokio::time::timeout(readiness_timeout, async {
        loop {
            let endpoint = if legacy_login {
                &terminal_endpoint
            } else {
                rex_endpoint.as_ref().unwrap_or(&terminal_endpoint)
            };
            let mut url = backend.api.join(endpoint)?;
            url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" }).unwrap();
            let mut request = url.as_str().into_client_request()?;
            request.headers_mut().insert("Authorization", format!("Bearer {}", backend.token).parse()?);
            let (mut ws, _) = match connect_async(request).await {
                Ok(pair) => pair,
                Err(tokio_tungstenite::tungstenite::Error::Http(ref response))
                    if !legacy_login && login_user.is_some()
                        && matches!(response.status().as_u16(), 400 | 404) => {
                    legacy_login = true;
                    continue;
                }
                Err(tokio_tungstenite::tungstenite::Error::Http(ref response))
                    if backend.quota["guest"].as_str().is_some_and(|guest| guest.ends_with("-vm"))
                        && response.status().as_u16() == 409 => {
                    backend.check_state(&owner).await?;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
                Err(e) => {
                    backend.check_state(&owner).await?;
                    return Err(e.into());
                }
            };
            if let (Some(user), Some(op)) = (login_user.filter(|_| legacy_login), operation) {
                let buffered = login_rex(&mut ws, user, op).await?;
                if !buffered.is_empty() { ch.data_bytes(buffered).await?; }
                return Ok(ws);
            }
            match ws.next().await.transpose()? {
                Some(Message::Text(ready)) if operation.is_some() && ready == "ready" => {
                    return Ok::<_, anyhow::Error>(ws);
                }
                Some(Message::Binary(bytes)) if operation.is_none() => {
                    if let Some(welcome) = &backend.welcome_message {
                        ch.data_bytes(
                            format!("\r\n{}\r\n\r\n", notice(welcome, color_terminal).replacen(
                                "Rex Server",
                                if color_terminal {
                                    "\x1b]8;;https://www.superlogical.com/rex\x1b\\\x1b[38;5;50mRex\x1b[39m\x1b]8;;\x1b\\ Server"
                                } else {
                                    "Rex Server (https://www.superlogical.com/rex)"
                                }, 1)).into_bytes(),
                        )
                        .await?;
                    }
                    ch.data_bytes(bytes).await?;
                    return Ok::<_, anyhow::Error>(ws);
                }
                Some(Message::Text(msg)) if !legacy_login && login_user.is_some()
                    && (msg.contains("unsupported guest session request") ||
                        msg.contains("expected a loopback connection or a login PTY")) => {
                    legacy_login = true;
                }
                Some(Message::Text(_)) | Some(Message::Close(_)) | None => {
                    backend.check_state(&owner).await?;
                    tokio::time::sleep(Duration::from_millis(500)).await
                }
                _ => continue,
            }
        }
    });
    let mut ws = tokio::select! {
        biased;
        result = ready => result.context("guest shell did not become ready")??,
        _ = progress => unreachable!(),
    };
    trace
        .event("shell_opened", Some(key), Some(&id), None)
        .await;
    loop {
        tokio::select! {
            event=ch.wait()=>match event?{
                Some(ChannelMsg::Data{data})=>ws.send(Message::Binary(data)).await?,
                Some(ChannelMsg::WindowChange{col_width,row_height,..}) if operation.is_none()=>{let (rows,cols)=size(col_width,row_height);ws.send(Message::Text(serde_json::json!({"rows":rows,"cols":cols}).to_string().into())).await?;},
                Some(ChannelMsg::Eof) if legacy_login=>{},
                Some(ChannelMsg::Eof) if operation.is_some()=>ws.send(Message::Text("eof".into())).await?,
                Some(ChannelMsg::Eof)=>ws.send(Message::Binary(vec![4].into())).await?,
                Some(ChannelMsg::Close)|None=>break,
                _=>{}
            },
            event=ws.next()=>match event{
                Some(Err(e))=>{backend.check_state(&owner).await?;return Err(e.into())},
                Some(Ok(Message::Binary(bytes)))=>ch.data_bytes(bytes).await?,
                Some(Ok(Message::Text(msg))) if operation.is_some() && msg.starts_with("exit:")=>return Ok(msg[5..].parse()?),
                Some(Ok(Message::Text(msg))) if operation.is_some() && msg.starts_with("stderr:")=>{if let Transport::Ssh(ch)=&mut ch {ch.extended_data_bytes(1,msg.as_bytes()[7..].to_vec()).await?;}},
                Some(Ok(Message::Text(err)))=>{backend.check_state(&owner).await?;bail!("{err}")},
                Some(Ok(Message::Close(_)))|None=>{backend.check_state(&owner).await?;break},
                _=>{}
            }
        }
    }
    Ok(0)
}
