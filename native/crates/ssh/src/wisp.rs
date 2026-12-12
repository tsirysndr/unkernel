// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! A Wisp v1 server (https://github.com/MercuryWorkshop/wisp-protocol) on
//! its own listener: a browser page's guest network backend
//! (js/core/net-wisp.ts). One WebSocket carries many TCP streams and UDP
//! flows; the server resolves names, refuses non-public destinations and
//! only answers the configured Origins (anything else gets 404).
//!
//! Handshake: the server's first packet is CONTINUE on stream 0 with the
//! per-stream packet credit; the client sends nothing before CONNECT. There
//! is no INFO packet (v2): the client would ignore one, and the v2 features
//! it carries (connect acknowledgements, half-close) are not used by it.
mod packet;
mod policy;
mod stream;

use anyhow::{Result, ensure};
use axum::{
    Router,
    body::Bytes,
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header::ORIGIN},
    response::{IntoResponse, Response},
};
use futures_util::{SinkExt, StreamExt};
use packet::{Packet, decode, encode, reason};
pub(crate) use policy::Policy;
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, sleep},
};

/// Packet credit per TCP stream: what the stream 0 CONTINUE announces.
const BUFFER: u32 = 128;
/// Streams per connection; a CONNECT past it is closed with 0x49.
const MAX_STREAMS: usize = 512;
/// Packets queued for the WebSocket across all streams; stream tasks stop
/// reading their sockets while it is full (UDP drops instead).
const OUT_QUEUE: usize = 256;
/// The largest WebSocket message accepted (the client coalesces to 64 KiB).
const MAX_MESSAGE: usize = 1024 * 1024 + 5;
/// A connection with no stream and no packet for this long is closed.
const CONNECTION_IDLE: Duration = Duration::from_secs(600);

/// From stream tasks to the connection's writer.
pub(crate) enum Event {
    Send(Bytes),
    Close { id: u32, generation: u64, reason: u8 },
}

pub(crate) struct Server {
    /// Origins (ASCII serialization, no trailing slash) allowed to connect.
    pub origins: Vec<String>,
    pub policy: Policy,
}

impl Server {
    fn allows(&self, headers: &HeaderMap) -> bool {
        headers
            .get(ORIGIN)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|origin| self.origins.iter().any(|o| o == origin))
    }
}

/// Any path upgrades: the public URL is proxied to this listener with its
/// path intact (`/wisp/`), and the client may also use `/`.
async fn upgrade(
    State(server): State<Arc<Server>>,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Response {
    if !server.allows(&headers) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ws {
        Ok(ws) => ws
            .max_message_size(MAX_MESSAGE)
            .on_upgrade(move |socket| connection(socket, server))
            .into_response(),
        Err(rejection) => rejection.into_response(),
    }
}

pub(crate) fn router(server: Arc<Server>) -> Router {
    Router::new().fallback(upgrade).with_state(server)
}

async fn connection(ws: WebSocket, server: Arc<Server>) {
    let (mut sink, mut source) = ws.split();
    let (out, mut events) = mpsc::channel::<Event>(OUT_QUEUE);
    if sink
        .send(Message::Binary(encode(0, &Packet::Continue(BUFFER))))
        .await
        .is_err()
    {
        return;
    }
    let mut streams: HashMap<u32, stream::Stream> = HashMap::new();
    let mut generation = 0u64;
    let idle = sleep(CONNECTION_IDLE);
    tokio::pin!(idle);
    loop {
        let sent = tokio::select! {
            message = source.next() => match message {
                Some(Ok(Message::Binary(raw))) => {
                    let Ok(frame) = decode(raw) else { continue };
                    let reply = match frame.packet {
                        Packet::Connect { stream_type, port, host } => {
                            if streams.contains_key(&frame.id) {
                                continue;
                            }
                            if streams.len() >= MAX_STREAMS {
                                Some(reason::THROTTLED)
                            } else if !matches!(stream_type, packet::TCP | packet::UDP) {
                                Some(reason::INVALID_INFO)
                            } else {
                                generation += 1;
                                let (tx, rx) = mpsc::channel(2 * BUFFER as usize);
                                let inflight = Arc::new(Default::default());
                                let cx = stream::Context {
                                    id: frame.id,
                                    generation,
                                    rx,
                                    inflight: Arc::clone(&inflight),
                                    out: out.clone(),
                                    policy: server.policy,
                                };
                                let udp = stream_type == packet::UDP;
                                let task = if udp {
                                    tokio::spawn(stream::udp(host, port, cx))
                                } else {
                                    tokio::spawn(stream::tcp(host, port, cx))
                                };
                                streams.insert(frame.id, stream::Stream { tx, inflight, generation, udp, task });
                                None
                            }
                        }
                        Packet::Data(data) => {
                            let Some(st) = streams.get(&frame.id) else { continue };
                            if st.udp {
                                // No credit on datagrams: drop when the flow is backed up.
                                let _ = st.tx.try_send(data);
                                None
                            } else {
                                st.inflight.fetch_add(1, Ordering::AcqRel);
                                match st.tx.try_send(data) {
                                    Ok(()) => None,
                                    // The task has ended; its CLOSE is on its way.
                                    Err(mpsc::error::TrySendError::Closed(_)) => None,
                                    // More packets than the credit allows.
                                    Err(mpsc::error::TrySendError::Full(_)) => {
                                        streams.remove(&frame.id).unwrap().task.abort();
                                        Some(reason::THROTTLED)
                                    }
                                }
                            }
                        }
                        Packet::Close(_) => {
                            if let Some(st) = streams.remove(&frame.id) {
                                st.task.abort();
                            }
                            None
                        }
                        Packet::Continue(_) => None,
                    };
                    match reply {
                        Some(reason) => sink.send(Message::Binary(encode(frame.id, &Packet::Close(reason)))).await,
                        None => Ok(()),
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => continue,
            },
            event = events.recv() => match event {
                Some(Event::Send(data)) => sink.send(Message::Binary(data)).await,
                Some(Event::Close { id, generation, reason }) => {
                    // A stream ended on its own; a stale event for a reused id is skipped.
                    if streams.get(&id).is_some_and(|st| st.generation == generation) {
                        streams.remove(&id);
                        sink.send(Message::Binary(encode(id, &Packet::Close(reason)))).await
                    } else {
                        Ok(())
                    }
                }
                None => break,
            },
            _ = &mut idle, if streams.is_empty() => break,
        };
        if sent.is_err() {
            break;
        }
        idle.as_mut().reset(Instant::now() + CONNECTION_IDLE);
    }
    for (_, st) in streams.drain() {
        st.task.abort();
    }
    let _ = sink.close().await;
}

/// Normalize an allowed origin to the form browsers send.
pub(crate) fn origin(value: &str) -> Result<String> {
    let url = url::Url::parse(value)?;
    ensure!(
        matches!(url.scheme(), "http" | "https") && url.host().is_some() && url.path() == "/"
            && url.query().is_none() && url.fragment().is_none(),
        "expected an HTTP(S) origin such as https://example.com"
    );
    Ok(url.origin().ascii_serialization())
}

pub(super) async fn listen(addr: SocketAddr, origins: Vec<String>) -> Result<()> {
    ensure!(!origins.is_empty(), "wisp-listen needs at least one wisp-origins entry");
    let server = Arc::new(Server { origins, policy: Policy::default() });
    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("Wisp listening on ws://{}/ for {}", listener.local_addr()?, server.origins.join(", "));
    let app = router(server);
    tokio::spawn(async move {
        if let Err(error) = axum::serve(listener, app).await {
            tracing::error!(%error, "wisp listener stopped");
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests;
