// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! One task per Wisp stream: it owns the TCP connection or UDP socket,
//! writes the client's DATA to it and reads it into DATA packets for the
//! connection's writer. It ends with the CLOSE reason the client gets.
use super::{
    BUFFER, Event,
    packet::{Packet, encode, reason},
    policy::Policy,
};
use axum::body::Bytes;
use std::{
    io,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    time::{Instant, sleep},
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A TCP stream with no traffic either way for this long is closed (0x47).
pub(super) const TCP_IDLE: Duration = Duration::from_secs(600);
/// A UDP flow with no traffic either way for this long is closed (0x47).
pub(super) const UDP_IDLE: Duration = Duration::from_secs(60);
const READ_CHUNK: usize = 64 * 1024;
const MAX_DATAGRAM: usize = 65535;

/// What the connection keeps for an open stream.
pub(super) struct Stream {
    /// The client's DATA, in order. Capacity 2 * BUFFER: the credit
    /// scheme (see `forward`) never lets a conforming client exceed it.
    pub tx: mpsc::Sender<Bytes>,
    /// DATA packets received and not yet written to the socket.
    pub inflight: Arc<AtomicU32>,
    pub generation: u64,
    pub udp: bool,
    pub task: tokio::task::JoinHandle<()>,
}

pub(super) struct Context {
    pub id: u32,
    pub generation: u64,
    pub rx: mpsc::Receiver<Bytes>,
    pub inflight: Arc<AtomicU32>,
    pub out: mpsc::Sender<Event>,
    pub policy: Policy,
}

fn connect_reason(e: &io::Error) -> u8 {
    match e.kind() {
        io::ErrorKind::ConnectionRefused => reason::REFUSED,
        io::ErrorKind::TimedOut => reason::TIMEOUT,
        io::ErrorKind::HostUnreachable
        | io::ErrorKind::NetworkUnreachable
        | io::ErrorKind::AddrNotAvailable => reason::UNREACHABLE,
        _ => reason::NETWORK,
    }
}

async fn connect(addrs: &[SocketAddr]) -> Result<TcpStream, u8> {
    let attempt = async {
        let mut last = reason::UNREACHABLE;
        for addr in addrs {
            match TcpStream::connect(addr).await {
                Ok(s) => return Ok(s),
                Err(e) => last = connect_reason(&e),
            }
        }
        Err(last)
    };
    tokio::time::timeout(CONNECT_TIMEOUT, attempt)
        .await
        .unwrap_or(Err(reason::TIMEOUT))
}

/// Run a TCP stream to completion and tell the connection how it ended.
pub(super) async fn tcp(host: String, port: u16, cx: Context) {
    let generation = cx.generation;
    let (id, out) = (cx.id, cx.out.clone());
    let reason = run_tcp(host, port, cx).await;
    let _ = out.send(Event::Close { id, generation, reason }).await;
}

async fn run_tcp(host: String, port: u16, mut cx: Context) -> u8 {
    let addrs = match cx.policy.resolve(&host, port).await {
        Ok(addrs) => addrs,
        Err(reason) => return reason,
    };
    let socket = match connect(&addrs).await {
        Ok(socket) => socket,
        Err(reason) => return reason,
    };
    let _ = socket.set_nodelay(true);
    let (mut reader, mut writer) = socket.into_split();
    let mut buf = vec![0u8; READ_CHUNK];
    // Credit: the client starts with BUFFER packets and sets its credit to
    // what each CONTINUE says. One goes out after every BUFFER / 2 packets
    // written to the socket, carrying BUFFER minus what is still queued.
    let mut consumed = 0u32;
    let idle = sleep(TCP_IDLE);
    tokio::pin!(idle);
    loop {
        tokio::select! {
            data = cx.rx.recv() => {
                let Some(data) = data else { return reason::NETWORK };
                if writer.write_all(&data).await.is_err() {
                    return reason::NETWORK;
                }
                cx.inflight.fetch_sub(1, Ordering::AcqRel);
                consumed += 1;
                if consumed >= BUFFER / 2 {
                    consumed = 0;
                    let queued = cx.inflight.load(Ordering::Acquire).min(BUFFER);
                    let credit = encode(cx.id, &Packet::Continue(BUFFER - queued));
                    if cx.out.send(Event::Send(credit)).await.is_err() {
                        return reason::NETWORK;
                    }
                }
            }
            read = reader.read(&mut buf) => match read {
                Ok(0) => return reason::VOLUNTARY,
                Ok(n) => {
                    let data = encode(cx.id, &Packet::Data(Bytes::copy_from_slice(&buf[..n])));
                    if cx.out.send(Event::Send(data)).await.is_err() {
                        return reason::NETWORK;
                    }
                }
                Err(_) => return reason::NETWORK,
            },
            _ = &mut idle => return reason::TRANSFER_TIMEOUT,
        }
        idle.as_mut().reset(Instant::now() + TCP_IDLE);
    }
}

/// Run a UDP flow (one remote address and port) to completion.
pub(super) async fn udp(host: String, port: u16, cx: Context) {
    let generation = cx.generation;
    let (id, out) = (cx.id, cx.out.clone());
    let reason = run_udp(host, port, cx).await;
    let _ = out.send(Event::Close { id, generation, reason }).await;
}

async fn run_udp(host: String, port: u16, mut cx: Context) -> u8 {
    let addrs = match cx.policy.resolve(&host, port).await {
        Ok(addrs) => addrs,
        Err(reason) => return reason,
    };
    let remote = addrs[0];
    let local: SocketAddr = if remote.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0u16; 8], 0).into() };
    let socket = match UdpSocket::bind(local).await {
        Ok(socket) => socket,
        Err(_) => return reason::NETWORK,
    };
    if let Err(e) = socket.connect(remote).await {
        return connect_reason(&e);
    }
    let mut buf = vec![0u8; MAX_DATAGRAM];
    let idle = sleep(UDP_IDLE);
    tokio::pin!(idle);
    loop {
        tokio::select! {
            data = cx.rx.recv() => {
                let Some(data) = data else { return reason::NETWORK };
                match socket.send(&data).await {
                    Ok(_) => {}
                    // The ICMP port unreachable of an earlier datagram.
                    Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => return reason::REFUSED,
                    // Oversized or otherwise unsendable datagrams are dropped, as a network would.
                    Err(_) => {}
                }
            }
            read = socket.recv(&mut buf) => match read {
                Ok(n) => {
                    let data = encode(cx.id, &Packet::Data(Bytes::copy_from_slice(&buf[..n])));
                    // No flow control on datagrams: drop when the WebSocket is backed up.
                    if let Err(mpsc::error::TrySendError::Closed(_)) = cx.out.try_send(Event::Send(data)) {
                        return reason::NETWORK;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => return reason::REFUSED,
                Err(_) => return reason::NETWORK,
            },
            _ = &mut idle => return reason::TRANSFER_TIMEOUT,
        }
        idle.as_mut().reset(Instant::now() + UDP_IDLE);
    }
}
