// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use std::collections::HashMap;
use tokio::{
    net::TcpStream,
    sync::{Mutex, mpsc, oneshot},
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config, tungstenite::Message,
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub enum Event {
    Data(Vec<u8>),
    Credit(u32),
    Closed,
}

enum Command {
    Open(u32, Vec<u8>, mpsc::Sender<Event>),
    Data(u32, Vec<u8>, oneshot::Sender<()>),
    Close(u32),
}

struct Session {
    commands: mpsc::UnboundedSender<Command>,
    last_id: u32,
    credit: u32,
}

pub struct Client {
    urls: Vec<String>,
    session: Mutex<Option<Session>>,
}

pub struct Flow {
    id: u32,
    commands: mpsc::UnboundedSender<Command>,
    events: mpsc::Receiver<Event>,
    pub credit: u32,
}

fn packet(kind: u8, id: u32, payload: &[u8]) -> Message {
    let mut msg = Vec::with_capacity(5 + payload.len());
    msg.push(kind);
    msg.extend(id.to_le_bytes());
    msg.extend(payload);
    Message::Binary(msg.into())
}

impl Client {
    pub fn new(urls: Vec<String>) -> Self {
        Self {
            urls,
            session: Mutex::new(None),
        }
    }

    pub async fn open(&self, host: &str, port: u16, udp: bool) -> Result<Flow> {
        let mut guard = self.session.lock().await;
        let session = match guard.as_mut() {
            Some(s) if !s.commands.is_closed() => s,
            _ => guard.insert(Session::connect(&self.urls).await?),
        };
        let id = session
            .last_id
            .checked_add(1)
            .context("Wisp stream IDs exhausted")?;
        session.last_id = id;
        let mut target = vec![if udp { 2 } else { 1 }];
        target.extend(port.to_le_bytes());
        target.extend(host.as_bytes());
        let (tx, events) = mpsc::channel(32);
        session
            .commands
            .send(Command::Open(id, target, tx))
            .ok()
            .context("Wisp disconnected")?;
        Ok(Flow {
            id,
            commands: session.commands.clone(),
            events,
            credit: session.credit,
        })
    }
}

impl Session {
    async fn connect(urls: &[String]) -> Result<Self> {
        let attempts = urls.iter().map(|url| Box::pin(Self::handshake(url)));
        let ((ws, credit), remaining) = futures_util::future::select_ok(attempts).await?;
        drop(remaining); // Cancel the other handshakes before accepting guest flows.
        let (commands, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            if let Err(e) = dispatch(ws, rx).await {
                eprintln!("Wisp relay: {e:#}");
            }
        });
        Ok(Self {
            commands,
            credit,
            last_id: 0,
        })
    }

    async fn handshake(url: &str) -> Result<(Socket, u32)> {
        let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(65536 + 5))
            .max_frame_size(Some(65536 + 5));
        let (mut ws, _) = connect_async_with_config(url, Some(config), false).await?;
        let hello = loop {
            match ws.next().await.context("Wisp disconnected")?? {
                Message::Binary(b) => break b,
                Message::Close(_) => bail!("Wisp closed during handshake"),
                _ => continue,
            }
        };
        ensure!(
            hello.len() == 9 && hello[..5] == [3, 0, 0, 0, 0],
            "invalid Wisp v1 greeting"
        );
        let credit = u32::from_le_bytes(hello[5..9].try_into()?);
        Ok((ws, credit))
    }
}

async fn dispatch(mut ws: Socket, commands: mpsc::UnboundedReceiver<Command>) -> Result<()> {
    let mut streams = HashMap::new();
    // Mark the session disconnected before waking flows that may immediately reconnect.
    let mut commands = commands;
    loop {
        let mut sent = None;
        let message = tokio::select! {
            command = commands.recv() => match command {
                Some(Command::Open(id, target, tx)) => {
                    if tx.is_closed() { continue; }
                    streams.insert(id, tx);
                    packet(1, id, &target)
                }
                Some(Command::Data(id, bytes, ack)) => {
                    if !streams.contains_key(&id) { continue; }
                    sent = Some(ack);
                    packet(2, id, &bytes)
                }
                Some(Command::Close(id)) => {
                    if streams.remove(&id).is_none() { continue; }
                    packet(4, id, &[2])
                }
                None => break,
            },
            frame = ws.next() => match frame.transpose()? {
                None | Some(Message::Close(_)) => break,
                Some(Message::Binary(b)) => {
                    ensure!(b.len() >= 5, "truncated Wisp packet");
                    let id = u32::from_le_bytes(b[1..5].try_into()?);
                    let Some(tx) = streams.get(&id) else { continue };
                    let event = match b[0] {
                        2 => Event::Data(b[5..].to_vec()),
                        3 if b.len() == 9 => Event::Credit(u32::from_le_bytes(b[5..9].try_into()?)),
                        4 => { streams.remove(&id); continue; }
                        _ => bail!("unexpected Wisp packet"),
                    };
                    // A stalled guest stream must not block every other stream.
                    if tx.try_send(event).is_ok() { continue; }
                    streams.remove(&id);
                    packet(4, id, &[3])
                }
                _ => continue,
            }
        };
        timeout(super::CONNECT, ws.send(message)).await??;
        if let Some(ack) = sent {
            let _ = ack.send(());
        }
    }
    Ok(())
}

impl Flow {
    pub async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        // At most one pending DATA per flow, even if the relay stops reading.
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(Command::Data(self.id, bytes.to_vec(), tx))
            .ok()
            .context("Wisp disconnected")?;
        rx.await.context("Wisp stream closed")
    }

    pub async fn recv(&mut self) -> Event {
        self.events.recv().await.unwrap_or(Event::Closed)
    }
}

impl Drop for Flow {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Close(self.id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    type Relay = WebSocketStream<TcpStream>;

    async fn accept(listener: &TcpListener) -> Result<Relay> {
        let mut ws = accept_async(listener.accept().await?.0).await?;
        ws.send(packet(3, 0, &1u32.to_le_bytes())).await?;
        Ok(ws)
    }

    async fn read(ws: &mut Relay) -> Result<(u8, u32, Bytes)> {
        let b = ws.next().await.context("missing packet")??.into_data();
        Ok((b[0], u32::from_le_bytes(b[1..5].try_into()?), b.slice(5..)))
    }

    #[tokio::test]
    async fn race_waits_for_a_valid_greeting_and_releases_losers() -> Result<()> {
        timeout(std::time::Duration::from_secs(5), async {
            let slow = TcpListener::bind("127.0.0.1:0").await?;
            let invalid = TcpListener::bind("127.0.0.1:0").await?;
            let ready = TcpListener::bind("127.0.0.1:0").await?;
            let urls = [&slow, &invalid, &ready]
                .iter()
                .map(|s| Ok(format!("ws://{}/", s.local_addr()?)))
                .collect::<Result<Vec<_>>>()?;
            let client = Client::new(urls);
            let server = async {
                let (slow, invalid, ready) =
                    tokio::try_join!(slow.accept(), invalid.accept(), ready.accept())?;
                let (mut slow, mut invalid, mut ready) = tokio::try_join!(
                    accept_async(slow.0),
                    accept_async(invalid.0),
                    accept_async(ready.0)
                )?;
                invalid.send(packet(2, 0, &[])).await?;
                assert!(matches!(
                    invalid.next().await,
                    None | Some(Err(_) | Ok(Message::Close(_)))
                ));
                ready.send(packet(3, 0, &8u32.to_le_bytes())).await?;
                let (kind, id, _) = read(&mut ready).await?;
                assert_eq!(kind, 1);
                // The stalled relay receives no guest stream and its socket is released.
                assert!(matches!(
                    slow.next().await,
                    None | Some(Err(_) | Ok(Message::Close(_)))
                ));
                ready.send(packet(4, id, &[2])).await?;
                Ok::<_, anyhow::Error>(())
            };
            let guest = async {
                let mut flow = client.open("web.test", 80, false).await?;
                assert_eq!(flow.credit, 8);
                assert!(matches!(flow.recv().await, Event::Closed));
                Ok::<_, anyhow::Error>(())
            };
            tokio::try_join!(server, guest)?;
            Ok(())
        })
        .await?
    }

    #[tokio::test]
    async fn concurrent_flows_share_a_socket_and_reconnect_after_disconnect() -> Result<()> {
        timeout(std::time::Duration::from_secs(5), async {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let client = Client::new(vec![format!("ws://{}/", listener.local_addr()?)]);
            let server = tokio::spawn(async move {
                let mut ws = accept(&listener).await?;
                let mut tcp = 0;
                let mut udp = 0;
                for _ in 0..2 {
                    let (kind, id, target) = read(&mut ws).await?;
                    assert_eq!(kind, 1);
                    match &target[..] {
                        b"\x01\x50\x00web.test" => tcp = id,
                        b"\x02\x35\x00dns.test" => udp = id,
                        _ => panic!("wrong destination"),
                    }
                }
                assert!(tcp != 0 && udp != 0 && tcp != udp);
                ws.send(packet(3, tcp, &0u32.to_le_bytes())).await?;
                let (kind, id, b) = read(&mut ws).await?;
                assert_eq!((kind, id, &b[..]), (2, udp, &b"query"[..]));
                ws.send(packet(2, udp, b"reply")).await?;
                ws.send(packet(2, udp, b"second")).await?;
                let (kind, id, b) = read(&mut ws).await?;
                assert_eq!((kind, id, &b[..]), (4, udp, &[2][..]));
                ws.send(packet(2, udp, b"late")).await?;
                ws.send(packet(3, tcp, &2u32.to_le_bytes())).await?;
                ws.send(packet(2, tcp, b"web")).await?;
                ws.close(None).await?;
                let mut ws = accept(&listener).await?;
                let (kind, id, _) = read(&mut ws).await?;
                assert_eq!(kind, 1);
                ws.send(packet(4, id, &[2])).await?;
                Ok::<_, anyhow::Error>(())
            });
            let (mut tcp, mut udp) = tokio::try_join!(
                client.open("web.test", 80, false),
                client.open("dns.test", 53, true)
            )?;
            assert_eq!(tcp.credit, 1);
            assert!(matches!(tcp.recv().await, Event::Credit(0)));
            udp.send(b"query").await?;
            assert!(matches!(udp.recv().await, Event::Data(b) if b == b"reply"));
            assert!(matches!(udp.recv().await, Event::Data(b) if b == b"second"));
            drop(udp);
            assert!(matches!(tcp.recv().await, Event::Credit(2)));
            assert!(matches!(tcp.recv().await, Event::Data(b) if b == b"web"));
            assert!(matches!(tcp.recv().await, Event::Closed));
            let mut fresh = client.open("new.test", 443, false).await?;
            assert!(matches!(fresh.recv().await, Event::Closed));
            server.await??;
            Ok(())
        })
        .await?
    }
}
