// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::lan::{GUEST, ethernet};
use anyhow::{Result, ensure};
use etherparse::PacketBuilder;
use smoltcp::wire::{IpProtocol, Ipv4Packet, TcpPacket};
use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    net::Ipv4Addr,
};

const MAX_CONNECTIONS: usize = 65_536;

// Only connection identities and receive sequence numbers cross a branch.
// The parent keeps all host sockets, queues and NAT state.
#[derive(Hash, Eq, PartialEq, Clone, Copy)]
struct Flow {
    peer: Ipv4Addr,
    peer_port: u16,
    guest_port: u16,
}

#[derive(Default)]
struct Connection {
    next: u32,
    local_fin: bool,
    peer_fin: bool,
}

#[derive(Default)]
pub struct BranchNetwork {
    connections: HashMap<Flow, Connection>,
}

impl BranchNetwork {
    // Observe frames at the guest boundary, including Linux frames whose
    // checksum is still partial. Ignore IP fragments and unrelated traffic.
    pub fn observe(&mut self, frame: &[u8], outgoing: bool) {
        if frame.get(12..14) != Some(&[8, 0]) {
            return;
        }
        let Ok(ip) = Ipv4Packet::new_checked(&frame[14..]) else {
            return;
        };
        if ip.version() != 4
            || ip.next_header() != IpProtocol::Tcp
            || ip.more_frags()
            || ip.frag_offset() != 0
        {
            return;
        }
        let Ok(tcp) = TcpPacket::new_checked(ip.payload()) else {
            return;
        };
        let (guest, peer, guest_port, peer_port) = if outgoing {
            (ip.src_addr(), ip.dst_addr(), tcp.src_port(), tcp.dst_port())
        } else {
            (ip.dst_addr(), ip.src_addr(), tcp.dst_port(), tcp.src_port())
        };
        if guest != GUEST {
            return;
        }
        let key = Flow {
            peer,
            peer_port,
            guest_port,
        };
        if tcp.rst() || (outgoing && tcp.syn() && !tcp.ack()) {
            self.connections.remove(&key);
            return;
        }
        if !outgoing && tcp.syn() && tcp.ack() {
            self.connections.insert(
                key,
                Connection {
                    next: (tcp.seq_number().0 as u32).wrapping_add(1),
                    ..Default::default()
                },
            );
        }
        let Some(conn) = self.connections.get_mut(&key) else {
            return;
        };
        if outgoing {
            if tcp.ack() {
                conn.next = tcp.ack_number().0 as u32;
            }
            conn.local_fin |= tcp.fin();
        } else {
            if tcp.seq_number().0 as u32 == conn.next {
                conn.next = conn
                    .next
                    .wrapping_add(tcp.payload().len() as u32 + u32::from(tcp.fin()));
            }
            conn.peer_fin |= tcp.fin();
        }
        if conn.local_fin && conn.peer_fin {
            self.connections.remove(&key);
        }
    }

    pub fn save(&self, out: &mut impl Write) -> Result<()> {
        ensure!(
            self.connections.len() <= MAX_CONNECTIONS,
            "too many TCP connections to checkpoint"
        );
        out.write_all(b"KNT1")?;
        out.write_all(&u32::try_from(self.connections.len())?.to_le_bytes())?;
        for (key, conn) in &self.connections {
            out.write_all(&key.peer.octets())?;
            out.write_all(&key.peer_port.to_be_bytes())?;
            out.write_all(&key.guest_port.to_be_bytes())?;
            out.write_all(&conn.next.to_be_bytes())?;
        }
        Ok(())
    }

    pub fn restore(&mut self, input: &mut impl Read, frames: &mut VecDeque<Vec<u8>>) -> Result<()> {
        let mut word = [0; 4];
        input.read_exact(&mut word)?;
        let count = u32::from_le_bytes(word);
        ensure!(
            count as usize <= MAX_CONNECTIONS,
            "invalid checkpoint TCP connection count"
        );
        for _ in 0..count {
            let mut record = [0; 12];
            input.read_exact(&mut record)?;
            let peer = Ipv4Addr::new(record[0], record[1], record[2], record[3]);
            let peer_port = u16::from_be_bytes([record[4], record[5]]);
            let guest_port = u16::from_be_bytes([record[6], record[7]]);
            let next = u32::from_be_bytes(record[8..].try_into()?);
            let mut packet = Vec::new();
            PacketBuilder::ipv4(peer.octets(), GUEST.octets(), 64)
                .tcp(peer_port, guest_port, next, 0)
                .rst()
                .write(&mut packet, &[])?;
            frames.push_back(ethernet(&packet));
            // Keep undelivered resets available if this child branches again.
            self.connections.insert(
                Flow {
                    peer,
                    peer_port,
                    guest_port,
                },
                Connection {
                    next,
                    ..Default::default()
                },
            );
        }
        Ok(())
    }
}
