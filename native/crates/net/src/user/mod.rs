// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

pub(crate) mod checkpoint;
mod dns;
pub(crate) mod forward;
mod lan;
pub(crate) mod overlay;
mod wisp;

use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use netstack_smoltcp::{StackBuilder, TcpStream as GuestTcp};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::mpsc,
    task::JoinSet,
    time::timeout,
};
use tokio_util::codec::{Framed, LengthDelimitedCodec};

const IDLE: Duration = Duration::from_secs(60);
const CONNECT: Duration = Duration::from_secs(15);
const MAX_FLOWS: usize = 1024;

pub async fn start(
    wisp: &[String],
    mtu: u16,
    forwards: &[forward::Forward],
    overlay: Option<overlay::Overlay>,
) -> Result<(tokio::task::JoinHandle<()>, UnixStream)> {
    start_with_listeners(wisp, mtu, forward::bind(forwards).await?, overlay, None)
}

pub(super) fn start_with_listeners(
    wisp: &[String],
    mtu: u16,
    listeners: Vec<(tokio::net::TcpListener, u16)>,
    overlay: Option<overlay::Overlay>,
    local_addresses: Option<Vec<IpAddr>>,
) -> Result<(tokio::task::JoinHandle<()>, UnixStream)> {
    let (guest, host) = UnixStream::pair()?;
    host.set_nonblocking(true)?;
    let host = tokio::net::UnixStream::from_std(host)?;
    let endpoint = (!wisp.is_empty()).then(|| Arc::new(wisp::Client::new(wisp.to_vec())));
    let task = tokio::spawn(async move {
        if let Err(e) = run(
            host,
            endpoint,
            mtu,
            listeners,
            overlay.map(Arc::new),
            local_addresses,
        )
        .await
        {
            eprintln!("user networking: {e:#}");
        }
    });
    Ok((task, guest))
}

fn nameserver() -> Option<IpAddr> {
    std::fs::read_to_string("/etc/resolv.conf")
        .ok()?
        .lines()
        .find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == "nameserver")
                .then(|| words.next()?.parse().ok())
                .flatten()
        })
}

fn destination(remote: SocketAddr, resolver: Option<IpAddr>) -> Option<SocketAddr> {
    let ip = if remote.ip() == lan::GATEWAY {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else if remote.ip() == lan::DNS && remote.port() == 53 {
        resolver?
    } else {
        remote.ip()
    };
    Some(SocketAddr::new(ip, remote.port()))
}

async fn run(
    host: tokio::net::UnixStream,
    endpoint: Option<Arc<wisp::Client>>,
    mtu: u16,
    listeners: Vec<(tokio::net::TcpListener, u16)>,
    overlay: Option<Arc<overlay::Overlay>>,
    local_addresses: Option<Vec<IpAddr>>,
) -> Result<()> {
    let codec = LengthDelimitedCodec::builder()
        .max_frame_length(65535 + 14)
        .new_codec();
    let (mut frames_out, mut frames_in) = Framed::new(host, codec).split::<bytes::Bytes>();
    let (stack, runner, udp, tcp) = StackBuilder::default()
        .mtu(mtu.into())
        .enable_tcp(true)
        .enable_udp(true)
        .enable_icmp(false)
        .build()?;
    let (mut ip_out, mut ip_in) = stack.split();
    let (mut udp_in, mut udp_out) = udp.context("missing UDP socket")?.split();
    let mut tcp = tcp.context("missing TCP listener")?;
    let mut tasks = JoinSet::new();
    let mut services = JoinSet::new();
    services.spawn(runner.context("missing IP stack")?);
    let (lan_tx, mut lan_rx) = mpsc::channel::<Vec<u8>>(64);
    // Keep each direction independently pollable under backpressure.
    let forwarding = !listeners.is_empty();
    let (forward_tx, forward_rx) = mpsc::channel(128);
    if forwarding {
        services.spawn(forward::run(listeners, forward_rx, lan_tx.clone(), mtu));
    }
    if let Some(client) = &overlay {
        client.start(&mut services, lan_tx.clone());
    }
    let tunnel = overlay.clone();
    let direct = endpoint.is_none();
    services.spawn(async move {
        let mut probes = JoinSet::new();
        while let Some(frame) = frames_in.next().await {
            let frame = frame?;
            while probes.try_join_next().is_some() {}
            let action = lan::input(&frame, mtu, forwarding);
            if let Some(lan::Action::Forward(port, ip)) = action {
                let _ = forward_tx.try_send((port, ip.to_vec()));
                continue;
            }
            if let Some(addresses) = &local_addresses
                && frame.get(12..14) == Some(&[8, 0])
                && let Ok(ip) = smoltcp::wire::Ipv4Packet::new_checked(&frame[14..])
                && (overlay::sandbox_blocked(&ip, addresses)
                    || ip.dst_addr().octets()[0] == 100 && ip.dst_addr().octets()[1] & 0xc0 == 64)
            {
                continue;
            }
            if let Some(client) = &tunnel
                && client.outbound(&frame).await.unwrap_or(true)
            {
                continue;
            }
            match action {
                Some(lan::Action::Echo(addr, reply)) if direct && probes.len() < 8 => {
                    let tx = lan_tx.clone();
                    probes.spawn(async move {
                        if let Ok(Ok(())) =
                            timeout(Duration::from_secs(3), lan::ping(addr, &reply)).await
                        {
                            let _ = tx.send(reply).await;
                        }
                    });
                }
                Some(lan::Action::Echo(..)) => (),
                Some(lan::Action::Reply(reply)) => {
                    if lan_tx.send(reply).await.is_err() {
                        break;
                    }
                }
                Some(lan::Action::Forward(..)) => unreachable!(),
                Some(lan::Action::Route(ip)) => ip_out.send(ip.to_vec()).await?,
                None => (),
            }
        }
        Ok(())
    });
    services.spawn(async move {
        loop {
            let frame = tokio::select! {
                Some(reply) = lan_rx.recv() => reply,
                packet = ip_in.next() => match packet {Some(ip) => lan::ethernet(&ip?), None=>break},
            };
            frames_out.send(frame.into()).await?;
        }
        Ok(())
    });
    let (reply_tx, mut reply_rx) = mpsc::channel(64);
    services.spawn(async move {
        while let Some(reply) = reply_rx.recv().await {
            udp_out.send(reply).await?;
        }
        Ok(())
    });
    let names = Arc::new(Mutex::new(dns::Names::default()));
    let resolver = nameserver();
    let mut flows = HashMap::<(SocketAddr, SocketAddr), mpsc::Sender<Vec<u8>>>::new();
    loop {
        tokio::select! {
            Some(done) = services.join_next() => {
                done??;
                break;
            }
            Some(done) = tasks.join_next() => {
                if let Some(key) = done? && flows.get(&key).is_some_and(|tx| tx.is_closed()) {
                    flows.remove(&key);
                }
            }
            Some((mut guest, _, remote)) = tcp.next() => {
                if tasks.len() >= MAX_FLOWS { continue; }
                let server = endpoint.clone();
                if (server.is_some() || overlay.is_some()) && remote == SocketAddr::from((lan::DNS, 53)) {
                    let names = names.clone();
                    let overlay = overlay.clone();
                    tasks.spawn(async move {
                        let _ = dns::serve_tcp(&mut guest, names, overlay, server.is_some(), resolver).await;
                        None
                    });
                } else {
                    let target = names.lock().unwrap().target(remote.ip());
                    let dest = destination(remote, resolver);
                    tasks.spawn(async move {
                        let _ = relay_tcp(&mut guest, server.as_deref(), &target, remote.port(), dest).await;
                        None
                    });
                }
            }
            Some((data, src, remote)) = udp_in.next() => {
                if (endpoint.is_some() || overlay.is_some()) && remote == SocketAddr::from((lan::DNS, 53)) {
                    if tasks.len() >= MAX_FLOWS {continue;}
                    let (names, overlay, replies) = (names.clone(), overlay.clone(), reply_tx.clone());
                    let wisp = endpoint.is_some();
                    tasks.spawn(async move {
                        if let Ok(Some(reply)) = dns::resolve(&data,&names,overlay.as_deref(),wisp,resolver,false).await {
                            let _ = replies.send((reply,remote,src)).await;
                        }
                        None
                    });
                    continue;
                }
                let key = (src, remote);
                if let Some(tx) = flows.get(&key) && !tx.is_closed() {
                    let _ = tx.try_send(data);
                    continue;
                }
                if tasks.len() >= MAX_FLOWS { continue; }
                let (tx, rx) = mpsc::channel(32);
                tx.try_send(data)?;
                flows.insert(key, tx);
                let server = endpoint.clone();
                let target = names.lock().unwrap().target(remote.ip());
                let replies = reply_tx.clone();
                let dest = destination(remote, resolver);
                tasks.spawn(async move {
                    let _ = relay_udp(rx, replies, key, server.as_deref(), &target, dest).await;
                    Some(key)
                });
            }
        }
    }
    Ok(())
}

async fn relay_tcp(
    guest: &mut GuestTcp,
    server: Option<&wisp::Client>,
    target: &str,
    port: u16,
    dest: Option<SocketAddr>,
) -> Result<()> {
    if let Some(client) = server {
        let mut flow = timeout(CONNECT, client.open(target, port, false)).await??;
        let mut buffer = [0; 16384];
        let mut eof = false;
        loop {
            tokio::select! {
                n = guest.read(&mut buffer), if flow.credit > 0 && !eof => {
                    let n = n?;
                    if n == 0 {eof=true;} else {flow.send(&buffer[..n]).await?; flow.credit-=1;}
                }
                packet = flow.recv() => match packet {
                    wisp::Event::Data(bytes) => guest.write_all(&bytes).await?,
                    wisp::Event::Credit(n) => flow.credit = n,
                    wisp::Event::Closed => break,
                },
                _ = tokio::time::sleep(IDLE), if eof => break,
            }
        }
    } else {
        let mut host =
            timeout(CONNECT, TcpStream::connect(dest.context("no nameserver")?)).await??;
        tokio::io::copy_bidirectional(guest, &mut host).await?;
    }
    guest.shutdown().await?;
    Ok(())
}

type Datagram = (Vec<u8>, SocketAddr, SocketAddr);
async fn relay_udp(
    mut rx: mpsc::Receiver<Vec<u8>>,
    replies: mpsc::Sender<Datagram>,
    (src, remote): (SocketAddr, SocketAddr),
    server: Option<&wisp::Client>,
    target: &str,
    dest: Option<SocketAddr>,
) -> Result<()> {
    if let Some(client) = server {
        let mut flow = timeout(CONNECT, client.open(target, remote.port(), true)).await??;
        loop {
            tokio::select! {
                Some(data) = rx.recv() => flow.send(&data).await?,
                packet = flow.recv() => match packet {
                    wisp::Event::Data(data) => replies.send((data, remote, src)).await?,
                    wisp::Event::Credit(n) => flow.credit = n,
                    wisp::Event::Closed => break,
                },
                _ = tokio::time::sleep(IDLE) => break,
            }
        }
    } else {
        let dest = dest.context("no nameserver")?;
        let socket = UdpSocket::bind(if dest.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })
        .await?;
        socket.connect(dest).await?;
        let mut buffer = vec![0; 65535];
        loop {
            tokio::select! {
                Some(data) = rx.recv() => {socket.send(&data).await?;}
                n = socket.recv(&mut buffer) => replies.send((buffer[..n?].to_vec(),remote,src)).await?,
                _ = tokio::time::sleep(IDLE) => break,
            }
        }
    }
    Ok(())
}
