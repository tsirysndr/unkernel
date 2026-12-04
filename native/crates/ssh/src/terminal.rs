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
    fn claim(&self, key: &str) -> Result<String> {
        let url = self.api.join(&format!("/v1/ssh-machines/{key}"))?;
        let mut request = self
            .http
            .put(url.as_str())
            .header("Authorization", format!("Bearer {}", self.token));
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
pub async fn run(
    ch: &mut Channel<Msg>,
    backend: Arc<Backend>,
    key: &str,
    public_key: &str,
    (rows, cols): (u16, u16),
    color_terminal: bool,
    trace: &super::Connection,
    operation: Option<&str>,
) -> Result<u32> {
    let owner = match &backend.guest_scope {
        Some(guest) => format!(
            "{:x}",
            Sha256::digest(format!("unkernel:ssh:{guest}:{key}"))
        ),
        None => key.to_owned(),
    };
    let router = backend;
    let mut backend = router.place(&owner, key).await?;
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
    async fn claim(backend: Arc<Backend>, owner: String) -> Result<String> {
        tokio::task::spawn_blocking(move || backend.claim(&owner)).await?
    }
    let id = match claim(backend.clone(), owner.clone()).await {
        Ok(id) => id,
        Err(e)
            if backend.node_id.is_some()
                && matches!(
                    e.to_string().as_str(),
                    "resource limit reached: vCPUs"
                        | "resource limit reached: memory"
                        | "resource limit reached: disk space"
                        | "machine placement is changing; reconnect to its gateway"
                ) =>
        {
            if operation.is_none() {
                ch.data_bytes(b"unkernel: checking another worker for your guest\r\n".to_vec())
                    .await?;
            }
            let origin = backend.node_id.clone().context("missing source worker")?;
            let moving = router.overflow(&owner, &origin);
            tokio::pin!(moving);
            backend = loop {
                tokio::select! {
                    result=&mut moving=>break result?,
                    _=tokio::time::sleep(Duration::from_secs(30)), if operation.is_none()=>ch.data_bytes(b"unkernel: moving your stopped guest; waiting for its private disk\r\n".to_vec()).await?,
                }
            };
            claim(backend.clone(), owner.clone()).await?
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
    let endpoint = match operation {
        Some(op) => format!("/v1/machines/{id}/rex/{op}"),
        None => format!("/v1/machines/{id}/terminals?rows={rows}&cols={cols}"),
    };
    let mut url = backend.api.join(&endpoint)?;
    url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
        .unwrap();
    let mut request = url.as_str().into_client_request()?;
    request.headers_mut().insert(
        "Authorization",
        format!("Bearer {}", backend.token).parse()?,
    );
    // The worker and the guest's PTY service start after the machine is admitted.
    let mut ws = tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            let (mut ws, _) = match connect_async(request.clone()).await {
                Ok(pair) => pair,
                Err(e) => {
                    backend.check_state(&owner).await?;
                    return Err(e.into());
                }
            };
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
                Some(Message::Text(_)) | Some(Message::Close(_)) | None => {
                    backend.check_state(&owner).await?;
                    tokio::time::sleep(Duration::from_millis(500)).await
                }
                _ => continue,
            }
        }
    })
    .await
    .context("guest shell did not become ready")??;
    trace
        .event("shell_opened", Some(key), Some(&id), None)
        .await;
    loop {
        tokio::select! {
            event=ch.wait()=>match event{
                Some(ChannelMsg::Data{data})=>ws.send(Message::Binary(data)).await?,
                Some(ChannelMsg::WindowChange{col_width,row_height,..}) if operation.is_none()=>{let (rows,cols)=size(col_width,row_height);ws.send(Message::Text(serde_json::json!({"rows":rows,"cols":cols}).to_string().into())).await?;},
                Some(ChannelMsg::Eof) if operation.is_some()=>ws.send(Message::Text("eof".into())).await?,
                Some(ChannelMsg::Eof)=>ws.send(Message::Binary(vec![4].into())).await?,
                Some(ChannelMsg::Close)|None=>break,
                _=>{}
            },
            event=ws.next()=>match event{
                Some(Err(e))=>{backend.check_state(&owner).await?;return Err(e.into())},
                Some(Ok(Message::Binary(bytes)))=>ch.data_bytes(bytes).await?,
                Some(Ok(Message::Text(msg))) if operation.is_some() && msg.starts_with("exit:")=>return Ok(msg[5..].parse()?),
                Some(Ok(Message::Text(msg))) if operation.is_some() && msg.starts_with("stderr:")=>ch.extended_data_bytes(1,msg.as_bytes()[7..].to_vec()).await?,
                Some(Ok(Message::Text(err)))=>{backend.check_state(&owner).await?;bail!("{err}")},
                Some(Ok(Message::Close(_)))|None=>{backend.check_state(&owner).await?;break},
                _=>{}
            }
        }
    }
    Ok(0)
}
