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
        // Bound the read-only check separately: claiming a healthy guest can
        // take longer because it may copy a private disk and boot a kernel.
        let probe = self
            .http
            .get(url.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .header("Authorization", format!("Bearer {}", self.token))
            .call()
            .map_err(super::worker_error)?;
        if probe.status().is_server_error() {
            bail!(super::WORKER_UNAVAILABLE);
        }
        drop(probe);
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
    (rows, cols): (u16, u16),
    trace: &super::Connection,
) -> Result<()> {
    let owner = match &backend.guest_scope {
        Some(guest) => format!(
            "{:x}",
            Sha256::digest(format!("unkernel:ssh:{guest}:{key}"))
        ),
        None => key.to_owned(),
    };
    let backend = backend.place(&owner).await?;
    if let Some(guest) = &backend.guest_scope {
        sqlx::query(
            "INSERT OR IGNORE INTO ssh_guest_owners(owner,fingerprint,guest) VALUES(?,?,?)",
        )
        .bind(&owner)
        .bind(key)
        .bind(guest)
        .execute(backend.state.db()?)
        .await?;
    }
    let api = backend.clone();
    let id = tokio::task::spawn_blocking({
        let owner = owner.clone();
        move || api.claim(&owner)
    })
    .await??;
    trace
        .event("machine_assigned", Some(key), Some(&id), None)
        .await;
    let mut url = backend.api.join(&format!(
        "/v1/machines/{id}/terminals?rows={rows}&cols={cols}"
    ))?;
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
                Some(Message::Binary(bytes)) => {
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
                Some(ChannelMsg::WindowChange{col_width,row_height,..})=>{let (rows,cols)=size(col_width,row_height);ws.send(Message::Text(serde_json::json!({"rows":rows,"cols":cols}).to_string().into())).await?;},
                Some(ChannelMsg::Eof)=>ws.send(Message::Binary(vec![4].into())).await?,
                Some(ChannelMsg::Close)|None=>break,
                _=>{}
            },
            event=ws.next()=>match event{
                Some(Err(e))=>{backend.check_state(&owner).await?;return Err(e.into())},
                Some(Ok(Message::Binary(bytes)))=>ch.data_bytes(bytes).await?,
                Some(Ok(Message::Text(err)))=>{backend.check_state(&owner).await?;bail!("{err}")},
                Some(Ok(Message::Close(_)))|None=>{backend.check_state(&owner).await?;break},
                _=>{}
            }
        }
    }
    Ok(())
}
