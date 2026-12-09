// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::lan;
use anyhow::{Context, Result, anyhow, ensure};
use futures_util::{StreamExt, stream};
use smoltcp::{
    iface::{Config, Interface, SocketSet},
    phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken},
    socket::tcp,
    time::Instant,
    wire::{HardwareAddress, IpCidr},
};
use std::{collections::HashMap, io, net::Ipv4Addr, num::NonZeroU16, str::FromStr, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinSet,
};

#[derive(Clone, Debug)]
pub struct Forward {
    host: NonZeroU16,
    guest: NonZeroU16,
}

impl Forward {
    pub fn ports(&self) -> (u16, u16) {
        (self.host.get(), self.guest.get())
    }
}

impl FromStr for Forward {
    type Err = anyhow::Error;
    fn from_str(text: &str) -> Result<Self> {
        let (host, guest) = text
            .split_once(':')
            .context("expected HOSTPORT:GUESTPORT")?;
        Ok(Self {
            host: host.parse().context("invalid host port")?,
            guest: guest.parse().context("invalid guest port")?,
        })
    }
}

pub(super) async fn bind(forwards: &[Forward]) -> Result<Vec<(TcpListener, u16)>> {
    let mut listeners = Vec::new();
    for f in forwards {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, f.host.get()))
            .await
            .with_context(|| format!("bind --forward 127.0.0.1:{}", f.host))?;
        listeners.push((listener, f.guest.get()));
    }
    Ok(listeners)
}

pub(super) async fn run(
    listeners: Vec<(TcpListener, u16)>,
    mut packets: mpsc::Receiver<(u16, Vec<u8>)>,
    frames: mpsc::Sender<Vec<u8>>,
    mtu: u16,
) -> io::Result<()> {
    let mut accepts = stream::select_all(listeners.into_iter().map(|state| {
        Box::pin(stream::unfold(state, |(listener, port)| async move {
            loop {
                match listener.accept().await {
                    Ok((host, _)) => return Some(((host, port), (listener, port))),
                    Err(e) => {
                        eprintln!("accept forward to guest port {port}: {e}");
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
        }))
    }));
    let mut flows = HashMap::<u16, mpsc::Sender<Vec<u8>>>::new();
    let mut tasks = JoinSet::new();
    let mut port = 49152u16;
    loop {
        tokio::select! {
            Some((host, guest_port)) = accepts.next(), if flows.len() < 256 => {
                loop {
                    port = port.checked_add(1).unwrap_or(49152);
                    if !flows.contains_key(&port) { break; }
                }
                let (tx, rx) = mpsc::channel(32);
                flows.insert(port, tx);
                let frames = frames.clone();
                tasks.spawn(async move {
                    if let Err(e) = relay(host, guest_port, port, rx, frames, mtu).await {
                        eprintln!("forward to guest port {guest_port}: {e:#}");
                    }
                    port
                });
            }
            packet = packets.recv() => {
                let Some((port, bytes)) = packet else { break };
                if let Some(tx) = flows.get(&port) { let _ = tx.try_send(bytes); }
            }
            Some(done) = tasks.join_next() => { flows.remove(&done?); }
        }
    }
    Ok(())
}

// Each forwarded host connection owns one active-open TCP socket. The LAN
// routes its replies by local port while smoltcp handles windows, FIN and retransmits.
struct Link {
    mtu: u16,
    incoming: Option<Vec<u8>>,
    outgoing: Vec<Vec<u8>>,
}
struct Input(Vec<u8>);
struct Output<'a>(&'a mut Vec<Vec<u8>>);

impl RxToken for Input {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}
impl TxToken for Output<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut packet = vec![0; len];
        let result = f(&mut packet);
        self.0.push(lan::ethernet(&packet));
        result
    }
}
impl Device for Link {
    type RxToken<'a> = Input;
    type TxToken<'a> = Output<'a>;
    fn receive(&mut self, _: Instant) -> Option<(Input, Output<'_>)> {
        Some((Input(self.incoming.take()?), Output(&mut self.outgoing)))
    }
    fn transmit(&mut self, _: Instant) -> Option<Output<'_>> {
        Some(Output(&mut self.outgoing))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut caps = DeviceCapabilities::default();
        caps.medium = Medium::Ip;
        caps.max_transmission_unit = self.mtu.into();
        caps
    }
}

async fn relay(
    mut host: TcpStream,
    guest_port: u16,
    local_port: u16,
    mut packets: mpsc::Receiver<Vec<u8>>,
    frames: mpsc::Sender<Vec<u8>>,
    mtu: u16,
) -> Result<()> {
    let mut link = Link {
        mtu,
        incoming: None,
        outgoing: Vec::new(),
    };
    let mut config = Config::new(HardwareAddress::Ip);
    config.random_seed = getrandom::u64()?;
    let mut iface = Interface::new(config, &mut link, std::time::Instant::now().into());
    iface.update_ip_addrs(|ips| ips.push(IpCidr::new(lan::FORWARD.into(), 24)).unwrap());
    let buffer = || tcp::SocketBuffer::new(vec![0; 32768]);
    let mut socket = tcp::Socket::new(buffer(), buffer());
    socket.set_timeout(Some(super::CONNECT.into()));
    socket
        .connect(iface.context(), (lan::GUEST, guest_port), local_port)
        .map_err(|e| anyhow!("connect to guest: {e}"))?;
    let mut sockets = SocketSet::new(Vec::new());
    let handle = sockets.add(socket);
    let mut connected = false;
    let mut host_fin = false;
    let mut guest_fin = false;
    let mut buf = [0; 16384];
    loop {
        let now = std::time::Instant::now().into();
        iface.poll(now, &mut link, &mut sockets);
        for frame in link.outgoing.drain(..) {
            frames.send(frame).await?;
        }
        let delay = iface.poll_delay(now, &sockets).map(Duration::from);
        let socket = sockets.get_mut::<tcp::Socket>(handle);
        if !connected
            && matches!(
                socket.state(),
                tcp::State::Established | tcp::State::CloseWait
            )
        {
            connected = true;
            socket.set_timeout(Some(super::IDLE.into()));
            // A quiet console or command still has a healthy TCP peer.
            socket.set_keep_alive(Some((super::IDLE / 2).into()));
        }
        if socket.state() == tcp::State::Closed {
            if !guest_fin {
                socket2::SockRef::from(&host).set_linger(Some(Duration::ZERO))?;
            }
            break;
        }
        if connected && !guest_fin && !socket.may_recv() {
            host.shutdown().await?;
            guest_fin = true;
        }
        let room = buf.len().min(socket.send_capacity() - socket.send_queue());
        tokio::select! {
            ready = host.readable(), if socket.can_send() && room > 0 && !host_fin => {
                ready?;
                match host.try_read(&mut buf[..room]) {
                    Ok(0) => { host_fin = true; socket.close(); }
                    Ok(n) => { ensure!(socket.send_slice(&buf[..n])? == n, "short TCP enqueue"); }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
                    Err(_) => socket.abort(),
                }
            }
            ready = host.writable(), if socket.can_recv() => {
                ready?;
                socket.recv(|data| match host.try_write(data) {
                    Ok(n) => (n, Ok(())),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => (0, Ok(())),
                    Err(e) => (0, Err(e)),
                })?.unwrap_or_else(|_| socket.abort());
            }
            packet = packets.recv() => {
                let Some(packet) = packet else { break };
                link.incoming = Some(packet);
            }
            _ = tokio::time::sleep(delay.unwrap_or_default()), if delay.is_some() => (),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn occupied_port_rolls_back_previous_listeners() -> Result<()> {
        let first = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let first_addr = first.local_addr()?;
        let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let forwards = [
            format!("{}:80", first_addr.port()).parse()?,
            format!("{}:443", occupied.local_addr()?.port()).parse()?,
        ];
        drop(first);
        let error = bind(&forwards).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&occupied.local_addr()?.to_string())
        );
        TcpListener::bind(first_addr).await?;
        Ok(())
    }
}
