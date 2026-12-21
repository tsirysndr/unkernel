// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use crate::{App, Error};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    extract::{
        Path, Query, Request, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::Response,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io, path::PathBuf, time::Duration};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
};
use unkernel_vsock::tty;

// Browser WebSockets cannot set Authorization. Accept the bearer credential
// on this upgrade only, and negotiate only the public protocol name.
pub(crate) fn authorized(request: &Request, key: &[u8; 32]) -> bool {
    let Some((prefix, id)) = request
        .uri()
        .path()
        .strip_suffix("/terminals")
        .and_then(|p| p.rsplit_once('/'))
    else {
        return false;
    };
    if request.method() != "GET" || prefix != "/v1/machines" || id.is_empty() {
        return false;
    }
    request
        .headers()
        .get("sec-websocket-protocol")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.split(',').find_map(|p| p.trim().strip_prefix("bearer.")))
        .and_then(|s| URL_SAFE_NO_PAD.decode(s).ok())
        .is_some_and(|token| bool::from(key.ct_eq(&Sha256::digest(token))))
}

#[derive(Deserialize)]
pub(crate) struct Size {
    pub(crate) rows: u16,
    pub(crate) cols: u16,
}

pub(crate) async fn open(
    State(state): State<App>,
    Path(selector): Path<String>,
    Query(size): Query<Size>,
    ws: WebSocketUpgrade,
) -> Result<Response, Error> {
    upgrade(state, selector, ws, Some(size), &[]).await
}

pub(crate) async fn tcp(
    State(state): State<App>,
    Path((selector, port)): Path<(String, u16)>,
    ws: WebSocketUpgrade,
) -> Result<Response, Error> {
    if port == 0 {
        return Err(Error::bad("Invalid guest port."));
    }
    let (path, lease) = {
        let store = state.lock().await;
        let id = store.resolve(&selector)?;
        let machine = store.machines.get(&id).ok_or_else(Error::missing)?;
        let live = machine
            .live
            .as_ref()
            .ok_or_else(|| Error::conflict("Machine is not running."))?;
        if store.bsdkrun {
            let os = machine.status.metadata.as_ref().and_then(|meta| meta.os);
            return bsdkrun_upgrade(live, ws, crate::bsdkrun::Session::Tcp(port), os).await;
        }
        (live.sockets.path().join("tty.sock"), live.access.terminal())
    };
    Ok(ws
        .max_message_size(65536)
        .on_upgrade(move |mut web| async move {
            let _lease = lease;
            let result = async {
                let mut stream = UnixStream::connect(path).await?;
                stream.write_all(&tty::open(&[], Some(port))?).await?;
                let (kind, body) =
                    tokio::time::timeout(Duration::from_secs(10), frame(&mut stream)).await??;
                tty::opened(kind, &body)?;
                web.send(Message::Text("ready".into())).await?;
                let (mut read, mut write) = stream.into_split();
                let (mut out, mut input) = (&mut web).split();
                let upstream = async {
                    while let Some(msg) = input.next().await {
                        match msg? {
                            Message::Binary(bytes) => write.write_all(&bytes).await?,
                            Message::Text(text) if text == "eof" => {
                                write.shutdown().await?;
                            }
                            Message::Close(_) => break,
                            _ => {}
                        }
                    }
                    Ok::<_, anyhow::Error>(())
                };
                let downstream = async {
                    let mut buf = [0; 16384];
                    loop {
                        let n = read.read(&mut buf).await?;
                        if n == 0 {
                            out.send(Message::Text("eof".into())).await?;
                            return Ok::<_, anyhow::Error>(());
                        }
                        out.send(Message::Binary(buf[..n].to_vec().into())).await?;
                    }
                };
                tokio::pin!(upstream);
                tokio::select! {
                    result = &mut upstream => result,
                    result = downstream => {
                        result?;
                        upstream.await
                    }
                }
            }
            .await;
            if let Err(e) = result {
                let _ = web.send(Message::Text(e.to_string().into())).await;
            }
            let _ = web.send(Message::Close(None)).await;
        }))
}

pub(crate) async fn rex(
    State(state): State<App>,
    Path((selector, operation)): Path<(String, String)>,
    ws: WebSocketUpgrade,
) -> Result<Response, Error> {
    // The emulated guest can take longer than Rex's default ten seconds
    // to start its first server under load.
    let subcommand = match operation.as_str() {
        "status" => "autostart-status",
        "dial" => "dial-stdio",
        _ => return Err(Error::missing()),
    };
    let args = [
        "/usr/local/bin/rex",
        "--timeout",
        "120s",
        "__internal",
        subcommand,
    ];
    upgrade(state, selector, ws, None, &args).await
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum HerdrOperation {
    Connect,
    Version,
    Locate,
    Platform,
}

#[derive(Deserialize)]
pub(crate) struct HerdrQuery {
    op: HerdrOperation,
    session: Option<String>,
}

impl HerdrQuery {
    fn arguments(self) -> Result<Vec<String>, Error> {
        use HerdrOperation::*;
        if let Some(session) = &self.session {
            let valid = session.len() <= 32
                && session
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && session
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b));
            if !matches!(self.op, Connect) || !valid {
                return Err(Error::bad("Invalid Herdr session."));
            }
        }
        let fixed: &[&str] = match self.op {
            Connect => &["/usr/local/bin/herdr-core", "connect"],
            Version => &["/usr/local/bin/herdr-core", "--version"],
            Locate => &[
                "/bin/sh",
                "-c",
                "p=/usr/local/bin/herdr-core; test -x \"$p\" || exit 127; printf '%s\\n' \"$p\"",
            ],
            Platform => &["/bin/sh", "-c", "exec uname -sm"],
        };
        let mut args: Vec<_> = fixed.iter().map(|arg| (*arg).to_owned()).collect();
        if let Some(session) = self.session {
            args.extend(["--session".to_owned(), session]);
        }
        Ok(args)
    }
}

pub(crate) async fn herdr(
    State(state): State<App>,
    Path(selector): Path<String>,
    Query(query): Query<HerdrQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, Error> {
    let args = query.arguments()?;
    let store = state.lock().await;
    let id = store.resolve(&selector)?;
    let machine = store.machines.get(&id).ok_or_else(Error::missing)?;
    let os = machine.status.metadata.as_ref().and_then(|meta| meta.os);
    if !store.bsdkrun || !matches!(os, Some("Linux" | "FreeBSD" | "NetBSD" | "OpenBSD")) {
        return Err(Error::missing());
    }
    let live = machine
        .live
        .as_ref()
        .ok_or_else(|| Error::conflict("Machine is not running."))?;
    bsdkrun_upgrade(live, ws, crate::bsdkrun::Session::Herdr(args), os).await
}

async fn upgrade(
    state: App,
    selector: String,
    ws: WebSocketUpgrade,
    size: Option<Size>,
    args: &[&str],
) -> Result<Response, Error> {
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (socket, lease, rex_stream) = {
        let store = state.lock().await;
        let id = store.resolve(&selector)?;
        let m = store.machines.get(&id).ok_or_else(Error::missing)?;
        if m.status.state != "running" {
            return Err(Error::conflict("Machine is not running."));
        }
        let os = m.status.metadata.as_ref().and_then(|meta| meta.os);
        let rex_stream = size.is_none() && matches!(os, Some("FreeBSD" | "XNU" | "Zircon"));
        if size.is_none() && !rex_stream && os != Some("Linux") {
            return Err(Error::bad(
                "Rex transport requires the Linux guest process service",
            ));
        }
        let live = m.live.as_ref().ok_or_else(Error::missing)?;
        let lease = live.access.terminal();
        if store.bsdkrun {
            let session = match size {
                Some(size) => crate::bsdkrun::Session::Shell(size),
                None => crate::bsdkrun::Session::Rex(args.last().is_some_and(|arg| arg == "dial-stdio")),
            };
            return bsdkrun_upgrade(live, ws, session, os).await;
        }
        if size.is_some() && m.status.metadata.as_ref().and_then(|meta| meta.os) == Some("Zircon") {
            let control = live.control.clone();
            let log = m.log.clone();
            let changed = m.log_changed.subscribe();
            return Ok(ws.protocols(["kwtty"]).max_message_size(65536).on_upgrade(
                move |web| async move {
                    let _lease = lease;
                    let _ = serial(web, control, log, changed).await;
                },
            ));
        }
        (live.sockets.path().join("tty.sock"), lease, rex_stream)
    };
    Ok(ws
        .protocols(["kwtty"])
        .max_message_size(65536)
        .on_upgrade(move |mut web| async move {
            let _lease = lease;
            let result = if rex_stream {
                relay_rex(
                    &mut web,
                    socket,
                    args.last().is_some_and(|x| x == "dial-stdio"),
                )
                .await
            } else {
                relay(&mut web, socket, size, &args).await
            };
            if let Err(e) = result {
                let _ = web.send(Message::Text(e.to_string().into())).await;
            }
            let _ = web.send(Message::Close(None)).await;
        }))
}

// Starnix exposes one serial console per machine. Reconnect to the same run
// and replay its recent output so an already idle prompt is visible.
async fn serial(
    mut web: WebSocket,
    control: tokio::sync::mpsc::Sender<crate::worker::Request>,
    log: crate::store::Log,
    mut changed: tokio::sync::watch::Receiver<()>,
) -> Result<()> {
    let mut offset = None;
    loop {
        changed.borrow_and_update();
        let (end, bytes) = {
            let log = log.lock().unwrap();
            let (_, bytes) = log.read_since(Some(log.run), offset);
            (log.end, bytes)
        };
        offset = Some(end);
        for part in bytes.chunks(16384) {
            web.send(Message::Binary(part.to_vec().into())).await?;
        }
        tokio::select! {
            result = changed.changed() => result?,
            _ = control.closed() => return Ok(()),
            msg = web.recv() => match msg.transpose()? {
                Some(Message::Binary(data)) => crate::worker::request(&control, b'i', data.to_vec()).await?,
                Some(Message::Close(_)) | None => return Ok(()),
                _ => {}
            }
        }
    }
}

pub(crate) async fn frame(r: &mut (impl AsyncReadExt + Unpin)) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0; 4];
    r.read_exact(&mut header).await?;
    let mut body = vec![0; u16::from_le_bytes([header[2], header[3]]) as usize];
    r.read_exact(&mut body).await?;
    Ok((header[0], body))
}

// BSD and XNU kwforward expose only the two fixed Rex operations. After
// OPENED, the socket carries the original bytes of the guest connection.
async fn relay_rex(web: &mut WebSocket, path: PathBuf, dial: bool) -> Result<()> {
    let mut stream = UnixStream::connect(path).await?;
    stream.write_all(&tty::rex(dial)?).await?;
    let (kind, body) = tokio::time::timeout(Duration::from_secs(10), frame(&mut stream)).await??;
    tty::opened(kind, &body)?;
    web.send(Message::Text("ready".into())).await?;
    let (mut reader, mut writer) = stream.into_split();
    let (mut output, mut input) = web.split();
    let to_guest = async {
        while let Some(msg) = input.next().await {
            match msg? {
                Message::Binary(bytes) => writer.write_all(&bytes).await?,
                Message::Text(text) if text == "eof" => writer.shutdown().await?,
                Message::Close(_) => break,
                _ => {}
            }
        }
        Ok(())
    };
    let from_guest = async {
        let mut buf = [0; 16384];
        let mut received = false;
        loop {
            let n = reader.read(&mut buf).await?;
            if n == 0 {
                let status = if dial || received { "exit:0" } else { "exit:1" };
                output.send(Message::Text(status.into())).await?;
                return Ok(());
            }
            received = true;
            output
                .send(Message::Binary(buf[..n].to_vec().into()))
                .await?;
        }
    };
    tokio::select! { result=to_guest=>result, result=from_guest=>result }
}

async fn relay(
    web: &mut WebSocket,
    path: PathBuf,
    size: Option<Size>,
    args: &[String],
) -> Result<()> {
    let mut stream = UnixStream::connect(path).await.context(
        "Independent shells require a guest with its console service running and vsock enabled.",
    )?;
    let request = tty::process(
        args,
        "",
        None,
        size.as_ref()
            .map(|s| u32::from(s.rows.max(1)) << 16 | u32::from(s.cols.max(1))),
        None,
        None,
    )?;
    stream.write_all(&request).await?;
    let (kind, body) = tokio::time::timeout(Duration::from_secs(10), frame(&mut stream))
        .await
        .context("Guest shell service did not respond.")?
        .context("Guest shell service is unavailable.")?;
    tty::opened(kind, &body)?;
    let raw = size.is_none();
    if raw {
        web.send(Message::Text("ready".into())).await?;
    }
    let (mut reader, mut writer) = stream.into_split();
    let (mut output, mut input) = web.split();
    let to_guest = async {
        while let Some(msg) = input.next().await {
            let (kind, data) = match msg? {
                Message::Binary(bytes) => (2, bytes),
                Message::Text(text) if raw && text == "eof" => {
                    writer.write_all(&[7, 0, 0, 0]).await?;
                    continue;
                }
                Message::Text(text) if !raw => {
                    let Size { rows, cols } = serde_json::from_str(&text)?;
                    ensure!(rows > 0 && cols > 0, "Invalid terminal size");
                    (
                        3,
                        [rows.to_le_bytes(), cols.to_le_bytes(), [0; 2], [0; 2]]
                            .concat()
                            .into(),
                    )
                }
                Message::Close(_) => break,
                _ => continue,
            };
            for chunk in data.chunks(8192) {
                let [lo, hi] = (chunk.len() as u16).to_le_bytes();
                writer.write_all(&[kind, 0, lo, hi]).await?;
                writer.write_all(chunk).await?;
            }
        }
        Ok(())
    };
    let from_guest = async {
        loop {
            let (kind, body) = frame(&mut reader).await?;
            match kind {
                8 if raw => {
                    output
                        .send(Message::Text(
                            format!("stderr:{}", String::from_utf8_lossy(&body)).into(),
                        ))
                        .await?
                }
                4 if raw => {
                    output
                        .send(Message::Text(
                            format!("exit:{}", unkernel_client::exit_status(&body)?).into(),
                        ))
                        .await?;
                    return Ok(());
                }
                2 | 8 => output.send(Message::Binary(body.into())).await?,
                4 => return Ok(()),
                5 => bail!("Guest shell: {}", String::from_utf8_lossy(&body)),
                _ => continue,
            }
        }
    };
    tokio::select! { result=to_guest=>result, result=from_guest=>result }
}

async fn bsdkrun_upgrade(
    live: &crate::store::Live,
    ws: WebSocketUpgrade,
    session: crate::bsdkrun::Session,
    os: Option<&'static str>,
) -> Result<Response, Error> {
    let port = std::fs::read_to_string(live.sockets.path().join("bsdkrun-agent"))
        .ok().and_then(|port| port.parse::<u16>().ok())
        .ok_or_else(|| Error::conflict("bsdkrun guest agent is starting"))?;
    let stream = tokio::time::timeout(Duration::from_secs(1), tokio::net::TcpStream::connect(("127.0.0.1", port)))
        .await.ok().and_then(Result::ok)
        .ok_or_else(|| Error::conflict("bsdkrun guest agent is unavailable"))?;
    let control = live.control.clone();
    let lease = live.access.terminal();
    let herdr = matches!(session, crate::bsdkrun::Session::Herdr(_));
    Ok(ws.protocols(["kwtty"]).max_message_size(65536).on_upgrade(
        move |mut web| async move {
            let _lease = lease;
            let result = tokio::select! {
                () = control.closed() => Ok(()),
                result = crate::bsdkrun::relay(&mut web, stream, session, os) => result,
            };
            if let Err(error) = result {
                if herdr {
                    let frame = format!("\x01{error}\n").into_bytes();
                    let _ = web.send(Message::Binary(frame.into())).await;
                    let _ = web.send(Message::Text("exit:1".into())).await;
                } else {
                    let _ = web.send(Message::Text(error.to_string().into())).await;
                }
            }
            let _ = web.send(Message::Close(None)).await;
        },
    ))
}
