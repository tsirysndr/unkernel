// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{
    borrow::Cow,
    io::{self, Write},
};

fn word(b: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([b[offset], b[offset + 1]])
}

fn sum(b: &[u8]) -> u32 {
    let (words, tail) = b.as_chunks::<2>();
    let pairs: u32 = words
        .iter()
        .map(|&w| u32::from(u16::from_be_bytes(w)))
        .sum();
    pairs + tail.first().map_or(0, |&v| u32::from(v) << 8)
}

fn checksum(mut sum: u32) -> u16 {
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn transport_checksum(segment: &mut [u8], protocol: u8, addresses: u32) {
    let field = match protocol {
        6 if segment.len() >= 20 => 16,
        17 if segment.len() >= 8 => 6,
        _ => return,
    };
    segment[field..field + 2].fill(0);
    let c = checksum(addresses + u32::from(protocol) + segment.len() as u32 + sum(segment));
    segment[field..field + 2]
        .copy_from_slice(&(if protocol == 17 && c == 0 { 0xffff } else { c }).to_be_bytes());
}

fn write_frame(out: &mut impl Write, frame: &[u8]) -> io::Result<()> {
    out.write_all(&(frame.len() as u32).to_be_bytes())?;
    out.write_all(frame)
}

/// Linux kwnet supplies partial transport checksums and IPv4 TSO frames.
/// Complete the offloads before handing Ethernet packets to a socket backend.
pub fn send(out: &mut impl Write, mut frame: Cow<'_, [u8]>, offload: bool) -> io::Result<()> {
    if !offload || frame.len() < 34 {
        return write_frame(out, &frame);
    }
    let ip = &frame[14..];
    if word(&frame, 12) == 0x86dd && ip.len() >= 40 {
        let end = 40 + usize::from(word(ip, 4));
        let proto = ip[6];
        if end <= ip.len() && matches!(proto, 6 | 17) {
            let addresses = sum(&ip[8..40]);
            transport_checksum(&mut frame.to_mut()[54..14 + end], proto, addresses);
        }
        return write_frame(out, &frame);
    }
    if word(&frame, 12) != 0x0800 || ip[0] >> 4 != 4 || word(ip, 6) & 0x3fff != 0 {
        return write_frame(out, &frame);
    }
    let ihl = usize::from(ip[0] & 15) * 4;
    let len = usize::from(word(ip, 2));
    let proto = ip[9];
    if ihl < 20 || !(ihl..=ip.len()).contains(&len) || !matches!(proto, 6 | 17) {
        return write_frame(out, &frame);
    }
    let addresses = sum(&ip[12..20]);
    if proto == 6 && len > 1500 && len >= ihl + 20 {
        let tcp = usize::from(ip[ihl + 12] >> 4) * 4;
        let header = ihl + tcp;
        if tcp >= 20 && header < len {
            let seq = u32::from_be_bytes(ip[ihl + 4..ihl + 8].try_into().unwrap());
            let id = word(ip, 4);
            let room = 1500 - header;
            for (i, payload) in ip[header..len].chunks(room).enumerate() {
                let mut packet = frame[..14 + header].to_vec();
                packet.extend_from_slice(payload);
                let ip = &mut packet[14..];
                let size = ip.len() as u16;
                ip[2..4].copy_from_slice(&size.to_be_bytes());
                ip[4..6].copy_from_slice(&id.wrapping_add(i as u16).to_be_bytes());
                ip[10..12].fill(0);
                let c = checksum(sum(&ip[..ihl]));
                ip[10..12].copy_from_slice(&c.to_be_bytes());
                let offset = i * room;
                let segment = &mut ip[ihl..];
                segment[4..8].copy_from_slice(&seq.wrapping_add(offset as u32).to_be_bytes());
                if offset + payload.len() < len - header {
                    segment[13] &= !0x09;
                }
                if i > 0 {
                    segment[13] &= !0x80;
                }
                transport_checksum(segment, proto, addresses);
                write_frame(out, &packet)?;
            }
            return Ok(());
        }
    }
    transport_checksum(&mut frame.to_mut()[14 + ihl..14 + len], proto, addresses);
    write_frame(out, &frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_have_wire_checksums_and_contiguous_sequences() {
        let mut frame = vec![0; 14 + 40 + 3001];
        frame[12..14].copy_from_slice(&0x0800u16.to_be_bytes());
        let ip = &mut frame[14..];
        ip[0] = 0x45;
        ip[2..4].copy_from_slice(&3041u16.to_be_bytes());
        ip[9] = 6;
        ip[12..20].copy_from_slice(&[10, 0, 2, 15, 10, 0, 2, 3]);
        ip[24..28].copy_from_slice(&0xfffffff0u32.to_be_bytes());
        ip[32] = 5 << 4;
        ip[33] = 0x99;
        for (i, byte) in ip[40..].iter_mut().enumerate() {
            *byte = i as u8;
        }
        let mut wire = vec![];
        send(&mut wire, Cow::Borrowed(&frame), true).unwrap();
        let mut wire = &wire[..];
        let mut payload = Vec::new();
        for flags in [0x90, 0x10, 0x19] {
            let len = u32::from_be_bytes(wire[..4].try_into().unwrap()) as usize;
            assert!(len <= 1514);
            let ip = &wire[18..4 + len];
            assert_eq!(checksum(sum(&ip[..20])), 0);
            assert_eq!(
                checksum(sum(&ip[12..20]) + 6 + (ip.len() - 20) as u32 + sum(&ip[20..])),
                0
            );
            let seq = u32::from_be_bytes(ip[24..28].try_into().unwrap());
            assert_eq!(seq, 0xfffffff0u32.wrapping_add(payload.len() as u32));
            assert_eq!(ip[33], flags);
            payload.extend_from_slice(&ip[40..]);
            wire = &wire[len + 4..];
        }
        assert!(wire.is_empty());
        assert_eq!(payload, frame[54..]);
    }
}
