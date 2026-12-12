// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! The loopback HTTP endpoint of one tab. The gateway's own clients (ureq for
//! HTTP, tokio-tungstenite for WebSockets) use it like a private worker's
//! machine API; every request becomes a stream on the tab's tunnel.
use super::{
    Tab,
    tunnel::{self, Event, Stream, Tunnel},
};
use anyhow::{Context, Result};
use axum::{
    Router,
    body::Body,
    extract::{FromRequestParts, Request, State, WebSocketUpgrade, ws::Message},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
};
use futures_util::{SinkExt, StreamExt, stream};
use std::{sync::Arc, time::Duration};

pub(super) const PORT_RANGE: std::ops::RangeInclusive<u16> = 45000..=49999;
/// How long a tab may take to answer a request head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(300);
/// A refused WebSocket carries a short error body.
const REFUSAL_LIMIT: usize = 64 * 1024;

pub(super) struct Proxy {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Binds the preferred port when it is free, otherwise a random free port in
/// the range that no other tab has recorded.
pub(super) async fn bind(tab: Arc<Tab>, preferred: Option<u16>, used: &[u16]) -> Result<Proxy> {
    let mut candidates: Vec<u16> = preferred.into_iter().collect();
    let span = u32::from(PORT_RANGE.end() - PORT_RANGE.start()) + 1;
    for _ in 0..64 {
        let port = PORT_RANGE.start() + (rand::random::<u32>() % span) as u16;
        if !used.contains(&port) && !candidates.contains(&port) {
            candidates.push(port);
        }
    }
    for port in candidates {
        let Ok(listener) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await else {
            continue;
        };
        let app = Router::new().fallback(handle).with_state(tab);
        let task = tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, app).await {
                tracing::error!(%error, port, "tab proxy stopped");
            }
        });
        return Ok(Proxy { port, task });
    }
    anyhow::bail!("no free loopback port for the tab proxy")
}

fn is_hop_by_hop(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "host" | "connection" | "keep-alive" | "transfer-encoding" | "content-length" | "upgrade"
            | "te" | "trailer" | "proxy-connection"
    ) || name.as_str().starts_with("sec-websocket-")
}

fn request_headers(headers: &HeaderMap) -> Vec<(String, String)> {
    headers
        .iter()
        .filter(|(name, _)| !is_hop_by_hop(name))
        .filter_map(|(name, value)| Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned())))
        .collect()
}

fn is_websocket(parts: &Parts) -> bool {
    parts
        .headers
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"))
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, [("cache-control", "no-store")], format!("{message}\n")).into_response()
}

async fn handle(State(tab): State<Arc<Tab>>, request: Request) -> Response {
    let Some(tunnel) = tab.tunnel() else {
        return error(StatusCode::SERVICE_UNAVAILABLE, "tab tunnel disconnected");
    };
    let (mut parts, body) = request.into_parts();
    let path = parts
        .uri
        .path_and_query()
        .map_or("/", |p| p.as_str())
        .to_owned();
    let headers = request_headers(&parts.headers);
    if is_websocket(&parts) {
        let upgrade = match WebSocketUpgrade::from_request_parts(&mut parts, &()).await {
            Ok(upgrade) => upgrade,
            Err(rejection) => return rejection.into_response(),
        };
        let protocol = parts
            .headers
            .get(header::SEC_WEBSOCKET_PROTOCOL)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(|v| v.trim().to_owned());
        let mut headers = headers;
        if let Some(protocol) = &protocol {
            headers.push(("sec-websocket-protocol".into(), protocol.clone()));
        }
        return match websocket(tunnel, &path, &headers, upgrade, protocol).await {
            Ok(response) => response,
            Err(error) => {
                tracing::debug!(%error, "tab websocket open failed");
                (StatusCode::BAD_GATEWAY, format!("{error}\n")).into_response()
            }
        };
    }
    match http(tunnel, parts.method.as_str(), &path, &headers, body).await {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!(%error, "tab request failed");
            (StatusCode::BAD_GATEWAY, format!("{error}\n")).into_response()
        }
    }
}

/// Receives frames until the tab answers the request or WebSocket head.
async fn head(stream: &mut Stream) -> Result<Event> {
    let next = tokio::time::timeout(HEAD_TIMEOUT, stream.events.recv())
        .await
        .context("tab did not answer in time")?;
    match next {
        Some(event @ (Event::Response { .. } | Event::Opened)) => Ok(event),
        Some(Event::Abort) => anyhow::bail!("tab aborted the request"),
        Some(_) => anyhow::bail!("tab answered out of order"),
        None => anyhow::bail!("tab tunnel closed"),
    }
}

fn response_head(status: u16, headers: &[(String, String)]) -> Result<axum::http::response::Builder> {
    let mut response = Response::builder().status(StatusCode::from_u16(status).context("invalid tab status")?);
    for (name, value) in headers {
        let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else { continue };
        if is_hop_by_hop(&name) {
            continue;
        }
        if let Ok(value) = HeaderValue::from_str(value) {
            response = response.header(name, value);
        }
    }
    Ok(response)
}

/// The response body as the tab streams it; one frame per payload so
/// `text/event-stream` samples and boot log lines reach the reader as they arrive.
fn body_stream(stream: Stream) -> Body {
    Body::from_stream(stream::unfold(Some(stream), |state| async move {
        let mut stream = state?;
        loop {
            match stream.events.recv().await {
                Some(Event::Payload(bytes)) => return Some((Ok(bytes), Some(stream))),
                Some(Event::End) => {
                    stream.finish();
                    return None;
                }
                Some(Event::Abort) => return Some((Err("tab aborted the response"), None)),
                None => return Some((Err("tab tunnel closed"), None)),
                Some(_) => continue,
            }
        }
    }))
}

async fn pump_body(tunnel: Arc<Tunnel>, id: u32, body: Body) -> Result<()> {
    let mut data = body.into_data_stream();
    while let Some(chunk) = data.next().await {
        let chunk = chunk.context("request body interrupted")?;
        for piece in chunk.chunks(tunnel::PAYLOAD_CHUNK) {
            tunnel
                .send(Message::Binary(tunnel::encode_payload(id, piece).into()))
                .await?;
        }
    }
    tunnel.send_text(tunnel::end_frame(id)).await
}

async fn http(
    tunnel: Arc<Tunnel>,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Body,
) -> Result<Response> {
    let mut stream = tunnel.open_http(method, path, headers).await?;
    let id = stream.id;
    let pump = tokio::spawn(pump_body(tunnel.clone(), id, body));
    let answer = head(&mut stream).await;
    let Event::Response { status, headers } = (match answer {
        Ok(event) => event,
        Err(error) => {
            pump.abort();
            return Err(error);
        }
    }) else {
        pump.abort();
        anyhow::bail!("tab opened a WebSocket for a request");
    };
    // The body pump continues on its own; an aborted upload aborts the stream.
    tokio::spawn(async move {
        if let Ok(Err(error)) = pump.await {
            tracing::debug!(%error, "tab request body not delivered");
            let _ = tunnel.send_text(tunnel::abort_frame(id)).await;
        }
    });
    Ok(response_head(status, &headers)?.body(body_stream(stream))?)
}

async fn websocket(
    tunnel: Arc<Tunnel>,
    path: &str,
    headers: &[(String, String)],
    upgrade: WebSocketUpgrade,
    protocol: Option<String>,
) -> Result<Response> {
    let mut stream = tunnel.open_ws(path, headers).await?;
    match head(&mut stream).await? {
        Event::Opened => {}
        Event::Response { status, headers } => {
            // The tab refused: relay its status instead of upgrading.
            let mut body = Vec::new();
            while let Some(event) = stream.events.recv().await {
                match event {
                    Event::Payload(bytes) if body.len() + bytes.len() <= REFUSAL_LIMIT => {
                        body.extend_from_slice(&bytes);
                    }
                    Event::Payload(_) => break,
                    Event::End => {
                        stream.finish();
                        break;
                    }
                    _ => break,
                }
            }
            return Ok(response_head(status, &headers)?.body(Body::from(body))?);
        }
        _ => unreachable!("head returns a response or an opened event"),
    }
    let upgrade = match protocol {
        Some(protocol) => upgrade.protocols([protocol]),
        None => upgrade,
    };
    Ok(upgrade.on_upgrade(move |socket| relay(socket, stream)))
}

async fn relay(mut client: axum::extract::ws::WebSocket, mut stream: Stream) {
    let tunnel = stream.tunnel().clone();
    let id = stream.id;
    loop {
        tokio::select! {
            message = client.next() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    if tunnel.send(Message::Binary(tunnel::encode_payload(id, &bytes).into())).await.is_err() { break }
                }
                Some(Ok(Message::Text(text))) => {
                    if tunnel.send_text(tunnel::text_frame(id, &text)).await.is_err() { break }
                }
                Some(Ok(Message::Close(frame))) => {
                    let (code, reason) = frame
                        .map(|f| (u16::from(f.code), f.reason.to_string()))
                        .unwrap_or((1000, String::new()));
                    let _ = tunnel.send_text(tunnel::close_frame(id, code, &reason)).await;
                    stream.finish();
                    break;
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Err(_)) | None => break,
            },
            event = stream.events.recv() => match event {
                Some(Event::Payload(bytes)) => {
                    if client.send(Message::Binary(bytes)).await.is_err() { break }
                }
                Some(Event::Text(text)) => {
                    if client.send(Message::Text(text.into())).await.is_err() { break }
                }
                Some(Event::Close { code, reason }) => {
                    stream.finish();
                    let _ = client.send(Message::Close(Some(axum::extract::ws::CloseFrame {
                        code, reason: reason.into(),
                    }))).await;
                    break;
                }
                Some(Event::Abort) | None => {
                    stream.finish();
                    let _ = client.send(Message::Close(Some(axum::extract::ws::CloseFrame {
                        code: 1011, reason: "tab stream closed".into(),
                    }))).await;
                    break;
                }
                Some(_) => continue,
            },
        }
    }
    let _ = client.close().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hop_by_hop_and_handshake_headers_stay_local() {
        let mut headers = HeaderMap::new();
        headers.insert("host", "127.0.0.1:45000".parse().unwrap());
        headers.insert("authorization", "Bearer t".parse().unwrap());
        headers.insert("content-length", "2".parse().unwrap());
        headers.insert("sec-websocket-key", "abc".parse().unwrap());
        headers.insert("x-unkernel-node", "n".parse().unwrap());
        let mut forwarded = request_headers(&headers);
        forwarded.sort();
        assert_eq!(
            forwarded,
            vec![("authorization".to_owned(), "Bearer t".to_owned()), ("x-unkernel-node".to_owned(), "n".to_owned())]
        );
        let head = response_head(200, &[("content-type".into(), "text/plain".into()), ("transfer-encoding".into(), "chunked".into())])
            .unwrap()
            .body(Body::empty())
            .unwrap();
        assert_eq!(head.headers().get("content-type").unwrap(), "text/plain");
        assert!(head.headers().get("transfer-encoding").is_none());
        assert!(response_head(1000, &[]).is_err());
    }
}
