// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! The multiplexed WebSocket between the gateway and a browser tab
//! (native/examples/try/PROTOCOL.md). Control frames are JSON text; payload
//! frames are binary with a 4-byte big-endian stream id prefix.
use anyhow::{Result, bail};
use axum::{
    body::Bytes,
    extract::ws::{Message, WebSocket},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use tokio::sync::{mpsc, watch};

pub(super) const PING_INTERVAL: Duration = Duration::from_secs(30);
const MISSED_PONGS: u32 = 3;
/// Larger request body chunks are split so a single frame stays small.
pub(super) const PAYLOAD_CHUNK: usize = 256 * 1024;

/// A frame from the tab that belongs to one stream.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Event {
    Response {
        status: u16,
        headers: Vec<(String, String)>,
    },
    Opened,
    Payload(Bytes),
    Text(String),
    End,
    Abort,
    Close {
        code: u16,
        reason: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Incoming {
    Pong,
    Stream(u32, Event),
}

fn headers_of(value: &Value) -> Vec<(String, String)> {
    value
        .as_object()
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| Some((k.to_ascii_lowercase(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn decode_text(text: &str) -> Option<Incoming> {
    let frame: Value = serde_json::from_str(text).ok()?;
    let kind = frame["type"].as_str()?;
    if kind == "pong" {
        return Some(Incoming::Pong);
    }
    if kind == "ping" {
        return None;
    }
    let id = u32::try_from(frame["id"].as_u64()?).ok()?;
    let event = match kind {
        "response" => Event::Response {
            status: u16::try_from(frame["status"].as_u64()?).ok()?,
            headers: headers_of(&frame["headers"]),
        },
        "opened" => Event::Opened,
        "text" => Event::Text(frame["data"].as_str()?.to_owned()),
        "end" => Event::End,
        "abort" => Event::Abort,
        "close" => Event::Close {
            code: frame["code"].as_u64().and_then(|c| u16::try_from(c).ok()).unwrap_or(1000),
            reason: frame["reason"].as_str().unwrap_or_default().to_owned(),
        },
        _ => return None,
    };
    Some(Incoming::Stream(id, event))
}

pub(super) fn decode_binary(bytes: Bytes) -> Option<(u32, Bytes)> {
    if bytes.len() < 4 {
        return None;
    }
    let id = u32::from_be_bytes(bytes[..4].try_into().ok()?);
    Some((id, bytes.slice(4..)))
}

pub(super) fn encode_payload(id: u32, data: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(4 + data.len());
    frame.extend_from_slice(&id.to_be_bytes());
    frame.extend_from_slice(data);
    frame
}

fn header_map(headers: &[(String, String)]) -> Value {
    Value::Object(headers.iter().map(|(k, v)| (k.clone(), json!(v))).collect())
}
pub(super) fn request_frame(id: u32, method: &str, path: &str, headers: &[(String, String)]) -> String {
    json!({"type":"request","id":id,"method":method,"path":path,"headers":header_map(headers)}).to_string()
}
pub(super) fn open_frame(id: u32, path: &str, headers: &[(String, String)]) -> String {
    json!({"type":"open","id":id,"path":path,"headers":header_map(headers)}).to_string()
}
pub(super) fn end_frame(id: u32) -> String {
    json!({"type":"end","id":id}).to_string()
}
pub(super) fn abort_frame(id: u32) -> String {
    json!({"type":"abort","id":id}).to_string()
}
pub(super) fn text_frame(id: u32, data: &str) -> String {
    json!({"type":"text","id":id,"data":data}).to_string()
}
pub(super) fn close_frame(id: u32, code: u16, reason: &str) -> String {
    json!({"type":"close","id":id,"code":code,"reason":reason}).to_string()
}
fn ping_frame() -> String {
    json!({"type":"ping"}).to_string()
}

/// One live connection from a tab. Dropping every `Stream` and the run loop
/// ending both leave the tunnel closed.
pub(super) struct Tunnel {
    out: mpsc::Sender<Message>,
    streams: Mutex<HashMap<u32, mpsc::UnboundedSender<Event>>>,
    next_http: AtomicU32,
    next_ws: AtomicU32,
    closed: watch::Sender<bool>,
}

/// The gateway's end of one stream. Dropping it before `finish` aborts the
/// stream on the tab.
pub(super) struct Stream {
    pub id: u32,
    tunnel: Arc<Tunnel>,
    pub events: mpsc::UnboundedReceiver<Event>,
    finished: bool,
}

impl Stream {
    pub(super) fn finish(&mut self) {
        self.finished = true;
    }
    pub(super) fn tunnel(&self) -> &Arc<Tunnel> {
        &self.tunnel
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.tunnel.streams.lock().unwrap().remove(&self.id);
        if !self.finished && !*self.tunnel.closed.borrow() {
            let _ = self.tunnel.out.try_send(Message::Text(abort_frame(self.id).into()));
        }
    }
}

impl Tunnel {
    pub(super) fn new() -> (Arc<Self>, mpsc::Receiver<Message>) {
        let (out, rx) = mpsc::channel(256);
        let tunnel = Arc::new(Self {
            out,
            streams: Default::default(),
            next_http: AtomicU32::new(1),
            next_ws: AtomicU32::new(2),
            closed: watch::channel(false).0,
        });
        (tunnel, rx)
    }

    pub(super) fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    pub(super) fn close(&self) {
        self.closed.send_replace(true);
    }

    pub(super) async fn send(&self, message: Message) -> Result<()> {
        if self.is_closed() {
            bail!("tab tunnel closed");
        }
        self.out
            .send(message)
            .await
            .map_err(|_| anyhow::anyhow!("tab tunnel closed"))
    }

    pub(super) async fn send_text(&self, frame: String) -> Result<()> {
        self.send(Message::Text(frame.into())).await
    }

    fn register(self: &Arc<Self>, id: u32) -> Stream {
        let (tx, events) = mpsc::unbounded_channel();
        self.streams.lock().unwrap().insert(id, tx);
        Stream {
            id,
            tunnel: self.clone(),
            events,
            finished: false,
        }
    }

    pub(super) async fn open_http(
        self: &Arc<Self>,
        method: &str,
        path: &str,
        headers: &[(String, String)],
    ) -> Result<Stream> {
        let id = self.next_http.fetch_add(2, Ordering::Relaxed);
        let stream = self.register(id);
        self.send_text(request_frame(id, method, path, headers)).await?;
        Ok(stream)
    }

    pub(super) async fn open_ws(
        self: &Arc<Self>,
        path: &str,
        headers: &[(String, String)],
    ) -> Result<Stream> {
        let id = self.next_ws.fetch_add(2, Ordering::Relaxed);
        let stream = self.register(id);
        self.send_text(open_frame(id, path, headers)).await?;
        Ok(stream)
    }

    fn dispatch(&self, incoming: Incoming) -> Option<u32> {
        match incoming {
            Incoming::Pong => None,
            Incoming::Stream(id, event) => {
                let sender = self.streams.lock().unwrap().get(&id).cloned();
                match sender {
                    Some(sender) if sender.send(event).is_ok() => None,
                    // The consumer went away: tell the tab once and forget the id.
                    Some(_) => {
                        self.streams.lock().unwrap().remove(&id);
                        Some(id)
                    }
                    None => None,
                }
            }
        }
    }

    /// Pumps frames in both directions until the socket closes, the tunnel is
    /// closed from the gateway side or the tab misses three pings.
    pub(super) async fn run(self: Arc<Self>, mut socket: WebSocket, mut rx: mpsc::Receiver<Message>) -> bool {
        let mut tab_closing = false;
        let mut closed = self.closed.subscribe();
        let mut ping = tokio::time::interval(PING_INTERVAL);
        ping.tick().await;
        let mut missed = 0u32;
        loop {
            tokio::select! {
                biased;
                _ = closed.changed() => break,
                outgoing = rx.recv() => match outgoing {
                    Some(message) => if socket.send(message).await.is_err() { break },
                    None => break,
                },
                incoming = socket.next() => {
                    let decoded = match incoming {
                        Some(Ok(Message::Text(text))) => decode_text(&text),
                        Some(Ok(Message::Binary(bytes))) => decode_binary(bytes)
                            .map(|(id, payload)| Incoming::Stream(id, Event::Payload(payload))),
                        Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                        Some(Ok(Message::Close(frame))) => {
                            tab_closing = frame.is_some_and(|f| f.code == 1000 && f.reason.as_str() == "tab closing");
                            break;
                        }
                        Some(Err(_)) | None => break,
                    };
                    let Some(decoded) = decoded else { continue };
                    if decoded == Incoming::Pong { missed = 0; }
                    if let Some(orphan) = self.dispatch(decoded)
                        && socket.send(Message::Text(abort_frame(orphan).into())).await.is_err() {
                        break;
                    }
                }
                _ = ping.tick() => {
                    missed += 1;
                    if missed > MISSED_PONGS || socket.send(Message::Text(ping_frame().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
        self.close();
        // Dropping the senders ends every consumer's event stream.
        self.streams.lock().unwrap().clear();
        let _ = socket.close().await;
        tab_closing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_frames_carry_a_big_endian_stream_id() {
        let frame = encode_payload(0x0102_0304, b"hi");
        assert_eq!(frame, vec![1, 2, 3, 4, b'h', b'i']);
        let (id, payload) = decode_binary(Bytes::from(frame)).unwrap();
        assert_eq!((id, payload.as_ref()), (0x0102_0304, &b"hi"[..]));
        assert!(decode_binary(Bytes::from_static(&[1, 2])).is_none());
    }

    #[test]
    fn control_frames_round_trip() {
        let request = request_frame(1, "PUT", "/v1/ssh-machines/abc", &[("authorization".into(), "Bearer t".into())]);
        let value: Value = serde_json::from_str(&request).unwrap();
        assert_eq!(value["type"], "request");
        assert_eq!(value["id"], 1);
        assert_eq!(value["headers"]["authorization"], "Bearer t");
        assert_eq!(
            decode_text(r#"{"type":"response","id":1,"status":200,"headers":{"Content-Type":"application/json"}}"#),
            Some(Incoming::Stream(1, Event::Response { status: 200, headers: vec![("content-type".into(), "application/json".into())] }))
        );
        assert_eq!(decode_text(r#"{"type":"opened","id":2}"#), Some(Incoming::Stream(2, Event::Opened)));
        assert_eq!(decode_text(r#"{"type":"text","id":2,"data":"x"}"#), Some(Incoming::Stream(2, Event::Text("x".into()))));
        assert_eq!(decode_text(r#"{"type":"close","id":2}"#), Some(Incoming::Stream(2, Event::Close { code: 1000, reason: String::new() })));
        assert_eq!(decode_text(r#"{"type":"end","id":3}"#), Some(Incoming::Stream(3, Event::End)));
        assert_eq!(decode_text(r#"{"type":"abort","id":3}"#), Some(Incoming::Stream(3, Event::Abort)));
        assert_eq!(decode_text(r#"{"type":"pong"}"#), Some(Incoming::Pong));
        assert_eq!(decode_text(r#"{"type":"response","id":"x"}"#), None);
        assert_eq!(decode_text("not json"), None);
        let open: Value = serde_json::from_str(&open_frame(2, "/v1/machines/m/terminals?rows=24&cols=80", &[])).unwrap();
        assert_eq!(open["path"], "/v1/machines/m/terminals?rows=24&cols=80");
        let close: Value = serde_json::from_str(&close_frame(2, 1000, "")).unwrap();
        assert_eq!(close["code"], 1000);
        assert_eq!(serde_json::from_str::<Value>(&text_frame(2, "d")).unwrap()["data"], "d");
        assert_eq!(serde_json::from_str::<Value>(&end_frame(1)).unwrap()["type"], "end");
    }

    #[tokio::test]
    async fn stream_ids_are_odd_for_http_and_even_for_websockets() {
        let (tunnel, mut rx) = Tunnel::new();
        let a = tunnel.open_http("GET", "/", &[]).await.unwrap();
        let b = tunnel.open_ws("/ws", &[]).await.unwrap();
        let c = tunnel.open_http("GET", "/", &[]).await.unwrap();
        assert_eq!((a.id, b.id, c.id), (1, 2, 3));
        for _ in 0..3 {
            assert!(matches!(rx.recv().await, Some(Message::Text(_))));
        }
        assert!(tunnel.dispatch(Incoming::Stream(1, Event::End)).is_none());
        drop(a);
        // A frame for a stream nobody reads is dropped without an abort.
        assert!(tunnel.dispatch(Incoming::Stream(1, Event::End)).is_none());
        let frame = rx.recv().await.unwrap();
        assert!(matches!(frame, Message::Text(text) if text.contains("abort")));
        drop(b);
        drop(c);
        drop(tunnel);
        assert!(rx.recv().await.is_some());
        assert!(rx.recv().await.is_some());
        assert!(rx.recv().await.is_none());
    }
}
