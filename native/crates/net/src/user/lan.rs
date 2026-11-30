// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use etherparse::PacketBuilder;
use smoltcp::wire::{DhcpMessageType, DhcpPacket, DhcpRepr, Ipv4Packet, UdpPacket};
use std::net::Ipv4Addr;

pub const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
pub const DNS: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 3);
pub const FORWARD: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 4);
pub const GUEST: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
const HOST_MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x35, 2];
const GUEST_MAC: [u8; 6] = [0x5a, 0x94, 0xef, 0xe4, 0x0c, 0xee];

pub fn ethernet(packet: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + packet.len());
    out.extend(GUEST_MAC);
    out.extend(HOST_MAC);
    out.extend([8, 0]);
    out.extend(packet);
    out
}

pub enum Action<'a> {
    Reply(Vec<u8>),
    Echo(Ipv4Addr, Vec<u8>),
    Forward(u16, &'a [u8]),
    Route(&'a [u8]),
}

pub fn input(frame: &[u8], mtu: u16, forwarding: bool) -> Option<Action<'_>> {
    let payload = frame.get(14..)?;
    match &frame[12..14] {
        [8, 6] => {
            if payload.len() < 28 || payload[..8] != [0, 1, 8, 0, 6, 4, 0, 1] {
                return None;
            }
            let target = &payload[24..28];
            if target != GATEWAY.octets()
                && target != DNS.octets()
                && !(forwarding && target == FORWARD.octets())
            {
                return None;
            }
            let mut reply = Vec::with_capacity(42);
            reply.extend(&frame[6..12]);
            reply.extend(HOST_MAC);
            reply.extend([8, 6, 0, 1, 8, 0, 6, 4, 0, 2]);
            reply.extend(HOST_MAC);
            reply.extend(target);
            reply.extend(&payload[8..18]);
            Some(Action::Reply(reply))
        }
        [8, 0] => {
            let ip = Ipv4Packet::new_checked(payload).ok()?;
            if ip.version() != 4 || ip.more_frags() || ip.frag_offset() != 0 {
                return None;
            }
            if forwarding && ip.dst_addr() == FORWARD {
                if ip.src_addr() != GUEST || ip.next_header() != smoltcp::wire::IpProtocol::Tcp {
                    return None;
                }
                let tcp = smoltcp::wire::TcpPacket::new_checked(ip.payload()).ok()?;
                return Some(Action::Forward(
                    tcp.dst_port(),
                    &payload[..usize::from(ip.total_len())],
                ));
            }
            if ip.next_header() == smoltcp::wire::IpProtocol::Icmp {
                let body = ip.payload();
                if ip.src_addr() != GUEST || body.len() < 8 || body[..2] != [8, 0] {
                    return None;
                }
                let addr = ip.dst_addr();
                if addr.is_multicast() || addr.is_broadcast() || addr.is_unspecified() {
                    return None;
                }
                let mut frame = Vec::new();
                PacketBuilder::ethernet2(HOST_MAC, GUEST_MAC)
                    .ipv4(addr.octets(), GUEST.octets(), 64)
                    .icmpv4_echo_reply(
                        u16::from_be_bytes([body[4], body[5]]),
                        u16::from_be_bytes([body[6], body[7]]),
                    )
                    .write(&mut frame, &body[8..])
                    .ok()?;
                return Some(if addr == GATEWAY || addr == DNS {
                    Action::Reply(frame)
                } else {
                    Action::Echo(addr, frame)
                });
            }
            if ip.next_header() == smoltcp::wire::IpProtocol::Udp {
                let udp = UdpPacket::new_checked(ip.payload()).ok()?;
                if (udp.src_port(), udp.dst_port()) == (68, 67) {
                    return dhcp(udp.payload(), mtu).map(Action::Reply);
                }
            }
            (ip.src_addr() == GUEST)
                .then_some(Action::Route(&payload[..usize::from(ip.total_len())]))
        }
        _ => None,
    }
}

fn dhcp(data: &[u8], mtu: u16) -> Option<Vec<u8>> {
    let packet = DhcpPacket::new_checked(data).ok()?;
    let mut reply = DhcpRepr::parse(&packet).ok()?;
    if reply.client_hardware_address.0 != GUEST_MAC
        || reply
            .server_identifier
            .is_some_and(|server| server != GATEWAY)
    {
        return None;
    }
    reply.message_type = match reply.message_type {
        DhcpMessageType::Discover => DhcpMessageType::Offer,
        DhcpMessageType::Request => {
            if reply.requested_ip.is_some_and(|ip| ip != GUEST) {
                DhcpMessageType::Nak
            } else {
                DhcpMessageType::Ack
            }
        }
        _ => return None,
    };
    reply.server_identifier = Some(GATEWAY);
    reply.server_ip = GATEWAY;
    reply.your_ip = if reply.message_type == DhcpMessageType::Nak {
        Ipv4Addr::UNSPECIFIED
    } else {
        GUEST
    };
    reply.router = Some(GATEWAY);
    reply.subnet_mask = Some(Ipv4Addr::new(255, 255, 255, 0));
    reply.dns_servers = Some([DNS].into_iter().collect());
    reply.lease_duration = Some(86400);
    reply.requested_ip = None;
    reply.parameter_request_list = None;
    let mtu_bytes = mtu.to_be_bytes();
    let options = [smoltcp::wire::DhcpOption {
        kind: 26,
        data: &mtu_bytes,
    }];
    reply.additional_options = &options;
    let mut body = vec![0; reply.buffer_len().max(300)];
    reply
        .emit(&mut DhcpPacket::new_unchecked(&mut body[..]))
        .ok()?;
    let mut frame = Vec::new();
    PacketBuilder::ethernet2(HOST_MAC, [255; 6])
        .ipv4(GATEWAY.octets(), [255; 4], 64)
        .udp(67, 68)
        .write(&mut frame, &body)
        .ok()?;
    Some(frame)
}

/// A datagram ICMP socket lets the host kernel validate and assign the
/// identifier. The guest gets its original identifier and sequence back.
pub async fn ping(addr: Ipv4Addr, reply: &[u8]) -> std::io::Result<()> {
    use smoltcp::wire::{Icmpv4Message, Icmpv4Packet};
    use socket2::{Domain, Protocol, Socket, Type};
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::ICMPV4))?;
    socket.set_nonblocking(true)?;
    let socket = tokio::net::UdpSocket::from_std(socket.into())?;
    socket.connect((addr, 0)).await?;

    // The reply was constructed above with a 14-byte Ethernet and a
    // 20-byte IPv4 header. Preserve the guest's echo data on the wire.
    let mut data = reply[34..].to_vec();
    let mut icmp = Icmpv4Packet::new_unchecked(&mut data[..]);
    icmp.set_msg_type(Icmpv4Message::EchoRequest);
    icmp.fill_checksum();
    socket.send(&data).await?;
    let mut received = vec![0; 65535];
    loop {
        let (size, from) = socket.recv_from(&mut received).await?;
        if from.ip() != addr {
            continue;
        }
        let mut bytes = &received[..size];
        // Darwin includes the IP header. Linux starts at the ICMP header.
        if bytes.first().is_some_and(|b| b >> 4 == 4) {
            // BSD ping sockets can return ip_len in host byte order without
            // the header length. recv_from already delimits the datagram.
            let header = usize::from(bytes[0] & 15) * 4;
            if header < 20 || header > bytes.len() || bytes[9] != 1 {
                continue;
            }
            bytes = &bytes[header..];
        }
        if bytes.len() >= 8 && bytes[..2] == [0, 0] && bytes[6..] == data[6..] {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arp_only_answers_for_the_two_virtual_addresses() {
        let mut request = vec![255; 6];
        request.extend(GUEST_MAC);
        request.extend([8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
        request.extend(GUEST_MAC);
        request.extend(GUEST.octets());
        request.extend([0; 6]);
        request.extend(DNS.octets());
        let Some(Action::Reply(reply)) = input(&request, 1500, false) else {
            panic!("missing DNS ARP reply")
        };
        assert_eq!(&reply[20..22], &[0, 2]);
        assert_eq!(&reply[28..32], &DNS.octets());
        assert_eq!(&reply[32..38], &GUEST_MAC);
        request[41] = 99;
        assert!(input(&request, 1500, false).is_none());
        assert!(input(&request[..14], 1500, false).is_none());
    }
}
