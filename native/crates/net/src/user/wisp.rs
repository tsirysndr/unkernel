// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, bail, ensure};
use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config, tungstenite::Message,
};

// A flow owns its WebSocket so a stalled destination cannot block other
// guest streams. Wisp v1 stream IDs and packet credit are per connection.
pub enum Event {
    Data(Vec<u8>),
    Credit,
    Closed,
}

pub struct Flow {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pub credit: u32,
}
fn packet(kind: u8, payload: &[u8]) -> Message {
    let mut msg = vec![kind, 1, 0, 0, 0];
    msg.extend(payload);
    Message::Binary(msg.into())
}

impl Flow {
    pub async fn open(url: &str, host: &str, port: u16, udp: bool) -> Result<Self> {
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
        let mut target = vec![if udp { 2 } else { 1 }];
        target.extend(port.to_le_bytes());
        target.extend(host.as_bytes());
        ws.send(packet(1, &target)).await?;
        Ok(Self { ws, credit })
    }
    pub async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        self.ws.send(packet(2, bytes)).await?;
        Ok(())
    }
    pub async fn recv(&mut self) -> Result<Event> {
        loop {
            match self.ws.next().await {
                None | Some(Ok(Message::Close(_))) => return Ok(Event::Closed),
                Some(Ok(Message::Binary(b))) => {
                    ensure!(
                        b.len() >= 5 && b[1..5] == [1, 0, 0, 0],
                        "invalid Wisp stream"
                    );
                    match b[0] {
                        2 => return Ok(Event::Data(b[5..].to_vec())),
                        3 if b.len() == 9 => {
                            self.credit = u32::from_le_bytes(b[5..9].try_into()?);
                            return Ok(Event::Credit);
                        }
                        4 => return Ok(Event::Closed),
                        _ => bail!("unexpected Wisp packet"),
                    }
                }
                Some(Err(e)) => return Err(e.into()),
                _ => continue,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::accept_async;

    #[tokio::test]
    async fn udp_preserves_datagrams_and_tcp_credit_updates() -> Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("ws://{}/", listener.local_addr()?);
        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await?;
            let mut ws = accept_async(socket).await?;
            ws.send(Message::binary([3, 0, 0, 0, 0, 4, 0, 0, 0].to_vec()))
                .await?;
            let connect = ws.next().await.unwrap()?.into_data();
            assert_eq!(&connect[..8], &[1, 1, 0, 0, 0, 2, 53, 0]);
            assert_eq!(&connect[8..], b"relay.test");
            let data = ws.next().await.unwrap()?.into_data();
            assert_eq!(&data[..], &[2, 1, 0, 0, 0, 42]);
            ws.send(packet(3, &2u32.to_le_bytes())).await?;
            ws.send(packet(2, &[7])).await?;
            ws.send(packet(4, &[2])).await?;
            Ok::<_, anyhow::Error>(())
        });
        let mut flow = Flow::open(&url, "relay.test", 53, true).await?;
        assert_eq!(flow.credit, 4);
        flow.send(&[42]).await?;
        assert!(matches!(flow.recv().await?, Event::Credit));
        assert_eq!(flow.credit, 2);
        assert!(matches!(flow.recv().await?, Event::Data(data) if data == [7]));
        assert!(matches!(flow.recv().await?, Event::Closed));
        server.await??;
        Ok(())
    }
}
