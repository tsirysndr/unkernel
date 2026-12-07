// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use super::lan;
use anyhow::{Result, ensure};
use smoltcp::wire::{IpProtocol, Ipv4Packet, TcpPacket, UdpPacket};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{Arc, RwLock},
};
use tokio::{sync::mpsc, task::JoinSet};
use ts_runtime::{DeviceState, Runtime, Status};
use ts_stack::{CreateSocket, netsock::RawSocket};

pub(crate) struct Overlay {
    local_addresses: Option<Vec<IpAddr>>,
    runtime: Runtime,
    sockets: [(IpProtocol, RawSocket); 3],
    status: RwLock<Option<Status>>,
    // A single overlay UDP endpoint keeps the resolver's replies distinct from
    // guest traffic. Requests sharing it are serialized and have independent IDs.
    resolver: tokio::sync::Mutex<ts_stack::netsock::UdpSocket>,
    resolver_port: u16,
    resolver_transaction: RwLock<Option<(SocketAddr, u16)>>,
    accept_routes: bool,
    exit: bool,
}

impl Overlay {
    pub async fn new(config: tailscale::Config, auth: Option<String>) -> Result<Self> {
        let runtime = Runtime::spawn((&config).into(), auth, (&config.key_state).into()).await?;
        let channel = runtime.channel().await?;
        let sockets = [
            (
                IpProtocol::Tcp,
                channel.raw_open(true, IpProtocol::Tcp).await?,
            ),
            (
                IpProtocol::Udp,
                channel.raw_open(true, IpProtocol::Udp).await?,
            ),
            (
                IpProtocol::Icmp,
                channel.raw_open(true, IpProtocol::Icmp).await?,
            ),
        ];
        let port = 49152 + (getrandom::u32()? % 16384) as u16;
        let resolver = channel
            .udp_bind((Ipv4Addr::UNSPECIFIED, port).into())
            .await?;
        Ok(Self {
            local_addresses: None,
            resolver_port: resolver.local_addr().port(),
            resolver_transaction: Default::default(),
            resolver: tokio::sync::Mutex::new(resolver),
            runtime,
            sockets,
            status: Default::default(),
            accept_routes: config.accept_routes,
            exit: config.exit_node.is_some(),
        })
    }

    pub fn isolate_sandbox(&mut self) -> Result<()> {
        self.local_addresses = Some(
            if_addrs::get_if_addrs()?
                .into_iter()
                .map(|iface| iface.ip())
                .collect(),
        );
        Ok(())
    }

    pub fn start(
        self: &Arc<Self>,
        services: &mut JoinSet<std::io::Result<()>>,
        frames: mpsc::Sender<Vec<u8>>,
    ) {
        for i in 0..self.sockets.len() {
            let overlay = self.clone();
            let frames = frames.clone();
            services.spawn(async move {
                loop {
                    let mut packet = overlay.sockets[i]
                        .1
                        .recv_bytes()
                        .await
                        .map_err(std::io::Error::other)?
                        .to_vec();
                    let Some(addr) = overlay.address() else {
                        continue;
                    };
                    let Ok(ip) = Ipv4Packet::new_checked(&packet[..]) else {
                        continue;
                    };
                    if ip.dst_addr() != addr {
                        continue;
                    }
                    if overlay.exit
                        && ip.next_header() == IpProtocol::Udp
                        && let Ok(udp) = UdpPacket::new_checked(ip.payload())
                        && udp.dst_port() == overlay.resolver_port
                        && udp.payload().len() >= 2
                        && *overlay.resolver_transaction.read().unwrap()
                            == Some((
                                (ip.src_addr(), udp.src_port()).into(),
                                u16::from_be_bytes([udp.payload()[0], udp.payload()[1]]),
                            ))
                    {
                        continue;
                    }
                    if translate(&mut packet, None, Some(lan::GUEST)).is_some()
                        && frames.send(lan::ethernet(&packet)).await.is_err()
                    {
                        return Ok(());
                    }
                }
            });
        }
        let overlay = self.clone();
        services.spawn(async move { overlay.monitor().await.map_err(std::io::Error::other) });
    }

    async fn monitor(&self) -> Result<()> {
        let status_path =
            std::env::var_os("UNKERNEL_SANDBOX_NETWORK_STATUS").map(std::path::PathBuf::from);
        let mut published = None;
        let mut state = self.runtime.watch_state();
        let mut peers = self.runtime.watch_netmap().await?;
        loop {
            let current = state.borrow_and_update().clone();
            match current {
                DeviceState::Running => {
                    let status = self.runtime.status().await?;
                    if let (Some(path), Some(node)) = (&status_path, &status.self_node) {
                        let info = serde_json::json!({"hostname":node.display_name.trim_end_matches('.'),"ip":node.ipv4});
                        if published.as_ref() != Some(&info) {
                            let tmp = path.with_extension("new");
                            std::fs::write(&tmp, info.to_string())?;
                            std::fs::rename(tmp, path)?;
                            published = Some(info);
                        }
                    }
                    *self.status.write().unwrap() = Some(status);
                }
                other => {
                    if published.take().is_some()
                        && let Some(path) = &status_path
                    {
                        let _ = std::fs::remove_file(path);
                    }
                    *self.status.write().unwrap() = None;
                    match other {
                        DeviceState::NeedsLogin(url) => {
                            eprintln!("[tailscale] to log in, visit {url}")
                        }
                        DeviceState::Failed(_) => eprintln!("[tailscale] registration failed"),
                        DeviceState::Expired => eprintln!("[tailscale] node key expired"),
                        DeviceState::NeedsMachineAuth => {
                            eprintln!("[tailscale] waiting for admin approval")
                        }
                        _ => (),
                    }
                }
            }
            tokio::select! { r = peers.changed() => r?, r = state.changed() => r? }
        }
    }

    fn address(&self) -> Option<Ipv4Addr> {
        match self
            .status
            .read()
            .unwrap()
            .as_ref()?
            .self_node
            .as_ref()?
            .ipv4
        {
            IpAddr::V4(ip) => Some(ip),
            _ => None,
        }
    }

    fn claims(&self, dst: Ipv4Addr) -> bool {
        if dst.is_broadcast()
            || dst.is_multicast()
            || dst.is_unspecified()
            || dst == lan::DNS
            || dst == lan::GATEWAY
            || dst == lan::GUEST
        {
            return false;
        }
        let addr = IpAddr::V4(dst);
        if self.exit || (dst.octets()[0] == 100 && dst.octets()[1] & 0xc0 == 64) {
            return true;
        }
        let status = self.status.read().unwrap();
        let Some(status) = status.as_ref() else {
            return self.accept_routes;
        };
        status.peers.iter().any(|p| {
            p.tailscale_ips.contains(&addr)
                || self.accept_routes
                    && p.allowed_routes
                        .iter()
                        .any(|r| r.prefix_len() > 0 && r.contains(&addr))
        })
    }

    pub async fn outbound(&self, frame: &[u8]) -> Result<bool> {
        if frame.get(12..14) != Some(&[8, 0]) {
            return Ok(false);
        }
        let Ok(ip) = Ipv4Packet::new_checked(&frame[14..]) else {
            return Ok(false);
        };
        if let Some(host) = &self.local_addresses {
            let dst = ip.dst_addr();
            let dhcp = (dst.is_broadcast() || dst == lan::GATEWAY)
                && ip.next_header() == IpProtocol::Udp
                && UdpPacket::new_checked(ip.payload())
                    .is_ok_and(|p| (p.src_port(), p.dst_port()) == (68, 67));
            let dns = dst == lan::DNS
                && match ip.next_header() {
                    IpProtocol::Udp => {
                        UdpPacket::new_checked(ip.payload()).is_ok_and(|p| p.dst_port() == 53)
                    }
                    IpProtocol::Tcp => {
                        TcpPacket::new_checked(ip.payload()).is_ok_and(|p| p.dst_port() == 53)
                    }
                    _ => false,
                };
            if !dhcp
                && (ip.src_addr() != lan::GUEST
                    || ip.version() != 4
                    || (!dns
                        && (dst.is_private()
                            || dst.is_loopback()
                            || dst.is_link_local()
                            || dst.octets()[0] == 0
                            || dst.octets()[0] >= 224
                            || host.contains(&IpAddr::V4(dst)))))
            {
                return Ok(true);
            }
        }
        if ip.version() != 4 || ip.src_addr() != lan::GUEST || !self.claims(ip.dst_addr()) {
            return Ok(false);
        }
        if let Some(addr) = self.address()
            && let Some((_, socket)) = self
                .sockets
                .iter()
                .find(|(proto, _)| *proto == ip.next_header())
        {
            let mut packet = frame[14..14 + usize::from(ip.total_len())].to_vec();
            if translate(&mut packet, Some(addr), None).is_some() {
                socket.send(&packet).await?;
            }
        }
        Ok(true)
    }

    // Resolve tailnet names locally. With an exit node, send all other questions
    // to its resolver; a disconnected exit must never fall through to host DNS.
    pub async fn dns(&self, query: &[u8]) -> Result<Option<Vec<u8>>> {
        use hickory_proto::{
            op::{Message, MessageType, ResponseCode},
            rr::{RData, Record, RecordType, rdata::A},
        };
        let req = Message::from_vec(query)?;
        ensure!(
            req.queries().len() == 1 && req.message_type() == MessageType::Query,
            "invalid DNS query"
        );
        let q = &req.queries()[0];
        let name = q.name().to_ascii().trim_end_matches('.').to_lowercase();
        let (found, local, ready) = {
            let status = self.status.read().unwrap();
            let status = status.as_ref();
            let found = status
                .and_then(|s| {
                    s.peers.iter().chain(&s.self_node).find(|p| {
                        let full = p.display_name.trim_end_matches('.');
                        full.eq_ignore_ascii_case(&name)
                            || full
                                .split('.')
                                .next()
                                .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                    })
                })
                .map(|p| p.ipv4);
            let local = !name.contains('.')
                || status
                    .and_then(|s| s.magic_dns_suffix.as_ref())
                    .is_some_and(|s| {
                        let suffix = s.trim_end_matches('.').to_lowercase();
                        name == suffix
                            || name
                                .strip_suffix(&suffix)
                                .is_some_and(|prefix| prefix.ends_with('.'))
                    });
            (found, local, status.is_some())
        };
        let mut resp = Message::new();
        resp.set_id(req.id())
            .set_message_type(MessageType::Response)
            .set_recursion_desired(req.recursion_desired())
            .set_recursion_available(true)
            .add_query(q.clone());
        if let Some(IpAddr::V4(ip)) = found {
            if q.query_type() == RecordType::A {
                resp.add_answer(Record::from_rdata(q.name().clone(), 60, RData::A(A(ip))));
            }
        } else if local {
            resp.set_response_code(if ready {
                ResponseCode::NXDomain
            } else {
                ResponseCode::ServFail
            });
        } else if self.exit {
            if q.query_type() == RecordType::AAAA {
                return Ok(Some(resp.to_vec()?));
            }
            if self.runtime.active_exit_node().is_some()
                && let Ok(Ok(reply)) =
                    tokio::time::timeout(super::CONNECT, self.exit_query(&req)).await
            {
                return Ok(Some(reply));
            }
            resp.set_response_code(ResponseCode::ServFail);
        } else {
            return Ok(None);
        }
        Ok(Some(resp.to_vec()?))
    }
    async fn exit_query(&self, req: &hickory_proto::op::Message) -> Result<Vec<u8>> {
        use hickory_proto::op::{Message, MessageType};
        let mut servers: Vec<SocketAddr> = self
            .runtime
            .control
            .ask(ts_runtime::control_runner::DnsConfig)
            .await?
            .into_iter()
            .flat_map(|dns| dns.resolvers)
            .map(|r| r.udp_addr())
            .filter(|s| s.is_ipv4())
            .collect();
        if servers.is_empty() {
            servers.extend(
                [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(8, 8, 8, 8)]
                    .map(|ip| SocketAddr::from((ip, 53))),
            );
        }
        let socket = self.resolver.lock().await;
        let source = self
            .address()
            .ok_or_else(|| anyhow::anyhow!("tailnet is offline"))?;
        let id = getrandom::u32()? as u16;
        let mut forwarded = req.clone();
        forwarded.set_id(id);
        let wire = forwarded.to_vec()?;
        for server in servers {
            *self.resolver_transaction.write().unwrap() = Some((server, id));
            socket.send_to_from(server, source.into(), &wire).await?;
            let result = tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    let (peer, bytes) = socket.recv_from_bytes().await?;
                    if peer == server
                        && let Ok(mut reply) = Message::from_vec(&bytes)
                        && reply.message_type() == MessageType::Response
                        && reply.id() == id
                        && reply.queries() == req.queries()
                    {
                        reply.set_id(req.id());
                        return Ok::<_, anyhow::Error>(reply.to_vec()?);
                    }
                }
            })
            .await;
            if let Ok(reply) = result {
                return reply;
            }
        }
        anyhow::bail!("exit DNS timed out")
    }
}

fn translate(bytes: &mut [u8], src: Option<Ipv4Addr>, dst: Option<Ipv4Addr>) -> Option<()> {
    let mut ip = Ipv4Packet::new_checked(bytes).ok()?;
    if ip.more_frags() || ip.frag_offset() != 0 {
        return None;
    }
    if let Some(addr) = src {
        ip.set_src_addr(addr);
    }
    if let Some(addr) = dst {
        ip.set_dst_addr(addr);
    }
    ip.fill_checksum();
    let (src, dst) = (ip.src_addr().into(), ip.dst_addr().into());
    match ip.next_header() {
        IpProtocol::Tcp => TcpPacket::new_checked(ip.payload_mut())
            .ok()?
            .fill_checksum(&src, &dst),
        IpProtocol::Udp => UdpPacket::new_checked(ip.payload_mut())
            .ok()?
            .fill_checksum(&src, &dst),
        IpProtocol::Icmp => (),
        _ => return None,
    }
    Some(())
}
