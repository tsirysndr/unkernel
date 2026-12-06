// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use crate::{App, Error, terminals::frame};
use anyhow::{Result, ensure};
use axum::{
    Json,
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Response},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{path::Path as SocketPath, time::Duration};
use tokio::{io::AsyncWriteExt, net::UnixStream, time::timeout};
use unkernel_vsock::tty;

const HELPER: &[u8] = include_bytes!("../guest/herder-control");

async fn run(path: &SocketPath) -> Result<Value> {
    let mut stream = UnixStream::connect(path).await?;
    let args = [
        "/bin/sh".into(),
        "-c".into(),
        include_str!("../guest/herder-setup.sh").into(),
        "herder-setup".into(),
        format!("{:x}", Sha256::digest(HELPER)),
    ];
    stream
        .write_all(&tty::process(&args, "", None, None, None, None)?)
        .await?;
    let (kind, body) = frame(&mut stream).await?;
    tty::opened(kind, &body)?;
    let mut output = Vec::new();
    let mut sent = false;
    loop {
        let (kind, body) = frame(&mut stream).await?;
        match kind {
            2 => {
                output.extend(body);
                ensure!(output.len() <= 32768, "oversized Herder response");
                if !sent && output == b"SEND_HELPER\n" {
                    for chunk in HELPER.chunks(4096) {
                        let [lo, hi] = (chunk.len() as u16).to_le_bytes();
                        stream.write_all(&[2, 0, lo, hi]).await?;
                        stream.write_all(chunk).await?;
                    }
                    stream.write_all(&[7, 0, 0, 0]).await?;
                    sent = true;
                    output.clear();
                }
            }
            4 => {
                let value: Value = serde_json::from_slice(&output)?;
                ensure!(
                    unkernel_client::exit_status(&body)? == 0 || value["error"].is_string(),
                    "Herder setup failed"
                );
                return Ok(value);
            }
            5 => anyhow::bail!("guest process failed"),
            _ => (),
        }
    }
}

pub(crate) async fn setup(
    State(state): State<App>,
    Path(selector): Path<String>,
) -> Result<Response, Error> {
    let (path, _lease) = {
        let store = state.lock().await;
        let id = store.resolve(&selector)?;
        let machine = store.machines.get(&id).ok_or_else(Error::missing)?;
        if machine.status.metadata.as_ref().and_then(|m| m.os) != Some("Linux") {
            return Err(Error::bad("Herder requires a Linux guest."));
        }
        let live = machine
            .live
            .as_ref()
            .filter(|_| machine.status.state == "running")
            .ok_or_else(|| Error::conflict("Start the guest before setting up Herder."))?;
        (live.sockets.path().join("tty.sock"), live.access.terminal())
    };
    let value = timeout(Duration::from_secs(130), run(&path))
        .await
        .map_err(|_| Error::conflict("Herder setup timed out."))??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response())
}
