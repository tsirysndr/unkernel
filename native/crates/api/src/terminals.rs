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
    rows: u16,
    cols: u16,
}

pub(crate) async fn open(
    State(state): State<App>,
    Path(selector): Path<String>,
    Query(size): Query<Size>,
    ws: WebSocketUpgrade,
) -> Result<Response, Error> {
    let (socket, lease) = {
        let store = state.lock().await;
        let id = store.resolve(&selector)?;
        let m = store.machines.get(&id).ok_or_else(Error::missing)?;
        if m.status.state != "running" {
            return Err(Error::conflict("Machine is not running."));
        }
        let live = m.live.as_ref().ok_or_else(Error::missing)?;
        (live.sockets.path().join("tty.sock"), live.access.terminal())
    };
    Ok(ws
        .protocols(["kwtty"])
        .max_message_size(65536)
        .on_upgrade(move |mut web| async move {
            let _lease = lease;
            if let Err(e) = relay(&mut web, socket, size).await {
                let _ = web.send(Message::Text(e.to_string().into())).await;
            }
            let _ = web.send(Message::Close(None)).await;
        }))
}

pub(crate) async fn frame(r: &mut (impl AsyncReadExt + Unpin)) -> io::Result<(u8, Vec<u8>)> {
    let mut header = [0; 4];
    r.read_exact(&mut header).await?;
    let mut body = vec![0; u16::from_le_bytes([header[2], header[3]]) as usize];
    r.read_exact(&mut body).await?;
    Ok((header[0], body))
}

async fn relay(web: &mut WebSocket, path: PathBuf, size: Size) -> Result<()> {
    let mut stream = UnixStream::connect(path).await.context(
        "Independent shells require a guest with its console service running and vsock enabled.",
    )?;
    let request = tty::process(
        &[],
        "",
        None,
        Some(u32::from(size.rows.max(1)) << 16 | u32::from(size.cols.max(1))),
        None,
        None,
    )?;
    stream.write_all(&request).await?;
    let (kind, body) = tokio::time::timeout(Duration::from_secs(10), frame(&mut stream))
        .await
        .context("Guest shell service did not respond.")?
        .context("Guest shell service is unavailable.")?;
    tty::opened(kind, &body)?;
    let (mut reader, mut writer) = stream.into_split();
    let (mut output, mut input) = web.split();
    let to_guest = async {
        while let Some(msg) = input.next().await {
            let (kind, data) = match msg? {
                Message::Binary(bytes) => (2, bytes),
                Message::Text(text) => {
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
                2 | 8 => output.send(Message::Binary(body.into())).await?,
                4 => return Ok(()),
                5 => bail!("Guest shell: {}", String::from_utf8_lossy(&body)),
                _ => continue,
            }
        }
    };
    tokio::select! { result=to_guest=>result, result=from_guest=>result }
}
