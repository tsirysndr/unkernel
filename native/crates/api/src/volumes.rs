// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::*;
use http_body_util::{BodyExt, Full, Limited};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::UnixStream;

pub(super) fn enabled() -> bool {
    std::env::var_os("UNKERNEL_BSDKRUN_VOLUME_SOCKET").is_some()
}

pub(super) async fn call(op: &str, body: &Value) -> Result<Value, Error> {
    let socket = std::env::var_os("UNKERNEL_BSDKRUN_VOLUME_SOCKET").ok_or_else(Error::missing)?;
    let request = async {
        let stream = UnixStream::connect(socket)
            .await
            .map_err(anyhow::Error::from)?;
        let (mut client, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(anyhow::Error::from)?;
        tokio::spawn(connection);
        let request = hyper::Request::post(format!("/volumes/{op}"))
            .header("host", "localhost")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(
                serde_json::to_vec(body).map_err(anyhow::Error::from)?,
            )))
            .map_err(anyhow::Error::from)?;
        let reply = client
            .send_request(request)
            .await
            .map_err(anyhow::Error::from)?;
        if !reply.status().is_success() {
            return Err(Error(reply.status(), "disk operation failed".into()));
        }
        let bytes = Limited::new(reply.into_body(), 512 * 1024)
            .collect()
            .await
            .map_err(|_| Error(StatusCode::BAD_GATEWAY, "invalid disk response".into()))?
            .to_bytes();
        if bytes.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&bytes)
            .map_err(|_| Error(StatusCode::BAD_GATEWAY, "invalid disk response".into()))
    };
    tokio::time::timeout(Duration::from_secs(35), request)
        .await
        .map_err(|_| Error(StatusCode::GATEWAY_TIMEOUT, "disk manager timed out".into()))?
}

pub(super) async fn manage(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, Error> {
    let store = app.lock().await;
    if !store.bsdkrun || !enabled() {
        return Err(Error::missing());
    }
    if let Some(expected) = headers.get("x-unkernel-node")
        && expected.as_bytes() != ssh::node_id(&store).await?.as_bytes()
    {
        return Err(Error::conflict("worker identity changed"));
    }
    let op = body["action"]
        .as_str()
        .ok_or_else(|| Error::bad("missing action"))?;
    if matches!(op, "attach" | "detach") {
        let key = body["key"].as_str().ok_or_else(Error::missing)?;
        let row: Option<i64> =
            sqlx::query_scalar("SELECT machine_id FROM ssh_accounts WHERE fingerprint=?")
                .bind(key)
                .fetch_optional(&store.db)
                .await
                .map_err(anyhow::Error::from)?
                .flatten();
        let m = row
            .and_then(|r| store.machines.get(&r))
            .ok_or_else(Error::missing)?;
        if body["instance"] != m.status.id || m.live.is_some() || m.restart {
            return Err(Error::conflict("stop this sandbox first"));
        }
        // Hold the lifecycle lock until the assignment is acknowledged.
        return Ok(Json(call(op, &body).await?));
    }
    if !matches!(op, "create" | "delete" | "list" | "peer") {
        return Err(Error::bad("invalid disk action"));
    }
    drop(store);
    Ok(Json(call(op, &body).await?))
}
