// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::{Backend, Connection, terminal};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures_util::{SinkExt, StreamExt};
use russh::{Channel, ChannelMsg, server::Msg};
use std::{sync::Arc, time::Duration};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

async fn setup(
    ch: &mut Channel<Msg>,
    backend: Arc<Backend>,
    key: &str,
    public_key: &str,
    trace: &Connection,
) -> Result<u32> {
    let mut script = Vec::new();
    loop {
        match ch.wait().await {
            Some(ChannelMsg::Data { data }) => {
                ensure!(
                    script.len() + data.len() <= 131072,
                    "SSH setup script too large"
                );
                script.extend_from_slice(&data);
            }
            Some(ChannelMsg::Eof) => break,
            Some(ChannelMsg::Close) | None => return Ok(1),
            _ => {}
        }
    }
    let (worker, owner, id) =
        terminal::claim_guest(backend, key, public_key, trace, None, true).await?;
    // Enrollment is optional on gateways without a public UDP ingress.
    let enroll = "/run/unkernel-tern-enroll.sock";
    let inspect = script.windows(b"@arch=".len()).any(|s| s == b"@arch=")
        && script.windows(b"@os=".len()).any(|s| s == b"@os=");
    let address = if inspect && std::path::Path::new(enroll).exists() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let request = async {
            let mut conn = tokio::net::UnixStream::connect(enroll).await?;
            conn.write_all(format!("{key} {owner} {id}\n").as_bytes()).await?;
            conn.shutdown().await?;
            let mut result = String::new();
            conn.take(64).read_to_string(&mut result).await?;
            Ok::<_, std::io::Error>(result.trim().parse::<std::net::Ipv6Addr>().ok())
        };
        tokio::time::timeout(Duration::from_secs(40), request).await.ok().and_then(Result::ok).flatten()
    } else {
        None
    };
    let mut url = worker
        .api
        .join(&format!("/v1/machines/{id}/terminals?rows=24&cols=100"))?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .map_err(|_| anyhow::anyhow!("invalid terminal URL"))?;
    let (mut ws, _) = loop {
        let mut request = url.as_str().into_client_request()?;
        request
            .headers_mut()
            .insert("Authorization", format!("Bearer {}", worker.token).parse()?);
        match connect_async(request).await {
            Ok(pair) => break pair,
            Err(tokio_tungstenite::tungstenite::Error::Http(response))
                if response.status().as_u16() == 409 =>
            {
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(err) => return Err(err.into()),
        }
    };
    // Public identity data travels in the raw input frame. All user-supplied
    // content goes to the helper in the owner's guest after its raw-mode ACK.
    let helper = STANDARD.encode(include_bytes!("../guest/tern-setup.sh"));
    let identity = if address.is_some() { public_key.as_bytes() } else { &[] };
    let fingerprint = base64::engine::general_purpose::STANDARD_NO_PAD.encode(hex::decode(key)?);
    let command = format!(
        "exec /bin/sh -c \"$(printf %s {helper} | base64 -d)\" tern-setup {} {} {fingerprint}\r",
        script.len(), identity.len()
    );
    let mut output =
        terminal::login_command(&mut ws, "user", &command, b"\x1eTERN_READY\x1f").await?;
    if !identity.is_empty() {
        ws.send(Message::Binary(identity.to_vec().into())).await?;
    }
    for chunk in script.chunks(8192) {
        ws.send(Message::Binary(chunk.to_vec().into())).await?;
    }
    loop {
        if let Some(end) = output.iter().position(|&b| b == b'\n') {
            ensure!(end < 64, "invalid setup header");
            let mut fields = std::str::from_utf8(&output[..end])?.split_whitespace();
            let code = fields.next().context("missing exit code")?.parse::<u32>()?;
            let out = fields
                .next()
                .context("missing stdout size")?
                .parse::<usize>()?;
            let err = fields
                .next()
                .context("missing stderr size")?
                .parse::<usize>()?;
            ensure!(
                fields.next().is_none() && out <= 2097152 && err <= 2097152,
                "invalid setup output size"
            );
            let data = &output[end + 1..];
            if data.len() >= out + err {
                if code == 0 && let Some(ip) = address
                    && data[..out].split(|b| *b == b'\n').any(|line| line == b"@unkernel_direct=ready")
                {
                    ch.data_bytes(format!("@addr={ip}\n").into_bytes()).await?;
                }
                for part in data[..out].chunks(16384) {
                    ch.data_bytes(part.to_vec()).await?;
                }
                for part in data[out..out + err].chunks(16384) {
                    ch.extended_data_bytes(1, part.to_vec()).await?;
                }
                return Ok(code);
            }
        } else {
            ensure!(output.len() < 64, "invalid setup response");
        }
        match ws.next().await.transpose()? {
            Some(Message::Binary(bytes)) => output.extend_from_slice(&bytes),
            Some(Message::Ping(_) | Message::Pong(_)) => {}
            _ => bail!("guest closed Tern setup before returning its result"),
        }
    }
}

pub(super) async fn serve(
    ch: &mut Channel<Msg>,
    backend: Arc<Backend>,
    key: &str,
    public_key: &str,
    trace: &Connection,
) -> Result<u32> {
    tokio::time::timeout(
        Duration::from_secs(240),
        setup(ch, backend, key, public_key, trace),
    )
    .await
    .context("Tern SSH setup timed out")?
}
