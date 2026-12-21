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

async fn exchange(
    op: &str,
    content_type: &str,
    payload: Bytes,
    limit: usize,
) -> Result<Bytes, Error> {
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
            .header("content-type", content_type)
            .body(Full::new(payload))
            .map_err(anyhow::Error::from)?;
        let reply = client
            .send_request(request)
            .await
            .map_err(anyhow::Error::from)?;
        if !reply.status().is_success() {
            return Err(Error(reply.status(), "disk operation failed".into()));
        }
        if content_type == "application/protobuf"
            && reply
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                != Some(content_type)
        {
            return Err(Error(
                StatusCode::BAD_GATEWAY,
                "invalid disk control response".into(),
            ));
        }
        let bytes = Limited::new(reply.into_body(), limit)
            .collect()
            .await
            .map_err(|_| Error(StatusCode::BAD_GATEWAY, "invalid disk response".into()))?
            .to_bytes();
        Ok(bytes)
    };
    tokio::time::timeout(Duration::from_secs(35), request)
        .await
        .map_err(|_| Error(StatusCode::GATEWAY_TIMEOUT, "disk manager timed out".into()))?
}

pub(super) async fn call(op: &str, body: &Value) -> Result<Value, Error> {
    let body = serde_json::to_vec(body).map_err(anyhow::Error::from)?;
    let bytes = exchange(op, "application/json", body.into(), 512 * 1024).await?;
    if bytes.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| Error(StatusCode::BAD_GATEWAY, "invalid disk response".into()))
}

pub(super) async fn control(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Result<Response, Error> {
    let store = app.lock().await;
    check_node(&store, &headers).await?;
    drop(store);
    if headers.get("content-type").and_then(|v| v.to_str().ok()) != Some("application/protobuf") {
        return Err(Error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "expected protobuf".into(),
        ));
    }
    let reply = exchange("peer-control", "application/protobuf", body, 4096).await?;
    Ok((
        [
            ("content-type", "application/protobuf"),
            ("cache-control", "no-store"),
        ],
        reply,
    )
        .into_response())
}

pub(super) async fn manage(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> Result<Response, Error> {
    let store = app.lock().await;
    check_node(&store, &headers).await?;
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
        return Ok(Json(call(op, &body).await?).into_response());
    }
    if !matches!(op, "create" | "create-formatted" | "delete" | "list" | "peer") {
        return Err(Error::bad("invalid disk action"));
    }
    drop(store);
    Ok((
        [("x-unkernel-disk-control", "protobuf-v1")],
        Json(call(op, &body).await?),
    )
        .into_response())
}

async fn check_node(store: &Store, headers: &axum::http::HeaderMap) -> Result<(), Error> {
    if !store.bsdkrun || !enabled() {
        return Err(Error::missing());
    }
    if let Some(expected) = headers.get("x-unkernel-node")
        && expected.as_bytes() != ssh::node_id(store).await?.as_bytes()
    {
        return Err(Error::conflict("worker identity changed"));
    }
    Ok(())
}
