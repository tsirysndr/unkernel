// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! The Wisp listener driven by tokio-tungstenite as the client.
use super::*;
use packet::Frame;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{self, client::IntoClientRequest},
};

type Client = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn serve(policy: Policy) -> SocketAddr {
    let server = Arc::new(Server { origins: vec!["http://localhost".into()], policy });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(axum::serve(listener, router(server)).into_future());
    addr
}

async fn connect(addr: SocketAddr, path: &str, origin: &str) -> Result<Client, tungstenite::Error> {
    let mut request = format!("ws://{addr}{path}").into_client_request().unwrap();
    request.headers_mut().insert("origin", origin.parse().unwrap());
    connect_async(request).await.map(|(ws, _)| ws)
}

async fn send(ws: &mut Client, id: u32, packet: Packet) {
    ws.send(tungstenite::Message::Binary(encode(id, &packet))).await.unwrap();
}

async fn recv(ws: &mut Client) -> Frame {
    loop {
        match ws.next().await.unwrap().unwrap() {
            tungstenite::Message::Binary(raw) => return decode(raw).unwrap(),
            _ => continue,
        }
    }
}

/// A TCP service that echoes what it reads and hangs up after "bye".
async fn echo_tcp() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = socket.read(&mut buf).await {
                    if n == 0 || socket.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                    if buf[..n].ends_with(b"bye") {
                        break;
                    }
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn origin_allow_list() {
    let addr = serve(Policy::default()).await;
    for (path, origin) in [("/", "https://evil.example"), ("/wisp/", "http://localhost/")] {
        match connect(addr, path, origin).await {
            Err(tungstenite::Error::Http(response)) => assert_eq!(response.status(), 404),
            other => panic!("expected 404 for {origin}: {other:?}"),
        }
    }
    // Without an Origin header (a non-browser client) too.
    let request = format!("ws://{addr}/").into_client_request().unwrap();
    assert!(matches!(connect_async(request).await, Err(tungstenite::Error::Http(r)) if r.status() == 404));
    // The handshake on both paths.
    for path in ["/", "/wisp/"] {
        let mut ws = connect(addr, path, "http://localhost").await.unwrap();
        assert_eq!(recv(&mut ws).await, Frame { id: 0, packet: Packet::Continue(BUFFER) });
    }
}

#[tokio::test]
async fn tcp_stream_round_trip() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let addr = serve(Policy { allow_local: true }).await;
        let echo = echo_tcp().await;
        let mut ws = connect(addr, "/wisp/", "http://localhost").await.unwrap();
        assert_eq!(recv(&mut ws).await, Frame { id: 0, packet: Packet::Continue(BUFFER) });

        send(&mut ws, 1, Packet::Connect { stream_type: packet::TCP, port: echo, host: "127.0.0.1".into() }).await;
        send(&mut ws, 1, Packet::Data(Bytes::from_static(b"hello"))).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 1, packet: Packet::Data(Bytes::from_static(b"hello")) });

        // BUFFER / 2 more packets earn a CONTINUE, with the data echoed around it.
        let mut echoed = 0;
        let mut credit = None;
        for _ in 0..BUFFER / 2 {
            send(&mut ws, 1, Packet::Data(Bytes::from_static(b"x"))).await;
        }
        while echoed < (BUFFER / 2) as usize || credit.is_none() {
            match recv(&mut ws).await {
                Frame { id: 1, packet: Packet::Data(d) } => echoed += d.len(),
                Frame { id: 1, packet: Packet::Continue(n) } => credit = Some(n),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!((1..=BUFFER).contains(&credit.unwrap()));

        // The service hangs up after "bye": a clean close.
        send(&mut ws, 1, Packet::Data(Bytes::from_static(b"bye"))).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 1, packet: Packet::Data(Bytes::from_static(b"bye")) });
        assert_eq!(recv(&mut ws).await, Frame { id: 1, packet: Packet::Close(reason::VOLUNTARY) });

        // A closed port is refused; a bad port and a bad stream type are invalid.
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        send(&mut ws, 2, Packet::Connect { stream_type: packet::TCP, port: closed, host: "127.0.0.1".into() }).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 2, packet: Packet::Close(reason::REFUSED) });
        send(&mut ws, 3, Packet::Connect { stream_type: packet::TCP, port: 0, host: "127.0.0.1".into() }).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 3, packet: Packet::Close(reason::INVALID_INFO) });
        send(&mut ws, 4, Packet::Connect { stream_type: 0x03, port: 80, host: "127.0.0.1".into() }).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 4, packet: Packet::Close(reason::INVALID_INFO) });

        // The client closes a stream; nothing comes back and the id is free again.
        send(&mut ws, 5, Packet::Connect { stream_type: packet::TCP, port: echo, host: "localhost".into() }).await;
        send(&mut ws, 5, Packet::Data(Bytes::from_static(b"ping"))).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 5, packet: Packet::Data(Bytes::from_static(b"ping")) });
        send(&mut ws, 5, Packet::Close(reason::VOLUNTARY)).await;
        send(&mut ws, 5, Packet::Connect { stream_type: packet::TCP, port: echo, host: "127.0.0.1".into() }).await;
        send(&mut ws, 5, Packet::Data(Bytes::from_static(b"again"))).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 5, packet: Packet::Data(Bytes::from_static(b"again")) });
        ws.close(None).await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn udp_flow_and_blocked_destinations() {
    tokio::time::timeout(Duration::from_secs(30), async {
        let echo = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = echo.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            while let Ok((n, from)) = echo.recv_from(&mut buf).await {
                echo.send_to(&buf[..n], from).await.unwrap();
            }
        });
        let addr = serve(Policy { allow_local: true }).await;
        let mut ws = connect(addr, "/", "http://localhost").await.unwrap();
        recv(&mut ws).await;
        send(&mut ws, 1, Packet::Connect { stream_type: packet::UDP, port, host: "127.0.0.1".into() }).await;
        send(&mut ws, 1, Packet::Data(Bytes::from_static(b"dgram"))).await;
        assert_eq!(recv(&mut ws).await, Frame { id: 1, packet: Packet::Data(Bytes::from_static(b"dgram")) });

        // The production policy refuses loopback and private destinations.
        let strict = serve(Policy::default()).await;
        let mut ws = connect(strict, "/", "http://localhost").await.unwrap();
        recv(&mut ws).await;
        for (id, host) in [(1, "127.0.0.1"), (2, "10.0.0.1"), (3, "[::ffff:127.0.0.1]"), (4, "localhost")] {
            send(&mut ws, id, Packet::Connect { stream_type: packet::TCP, port, host: host.into() }).await;
            assert_eq!(recv(&mut ws).await, Frame { id, packet: Packet::Close(reason::BLOCKED) }, "{host}");
        }
    })
    .await
    .unwrap();
}

#[test]
fn origins_normalize() {
    assert_eq!(origin("https://ssh.example.com/").unwrap(), "https://ssh.example.com");
    assert_eq!(origin("HTTP://Localhost:5173").unwrap(), "http://localhost:5173");
    assert_eq!(origin("https://a.example:443").unwrap(), "https://a.example");
    for bad in ["ssh.example.com", "https://a.example/wisp/", "https://a.example/?x", "ftp://a.example", "file:///x"] {
        assert!(origin(bad).is_err(), "{bad}");
    }
}
