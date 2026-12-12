// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//! Wisp v1 framing (https://github.com/MercuryWorkshop/wisp-protocol):
//! `[type u8][stream id u32 LE][payload]`, every integer little-endian.
//!
//! * CONNECT  `[stream type u8][port u16][hostname UTF-8]`, client to server
//! * DATA     bytes (one datagram on a UDP stream), both ways
//! * CONTINUE `[buffer remaining u32]` in packets, server to client
//! * CLOSE    `[reason u8]`, both ways
use axum::body::Bytes;

pub(super) const CONNECT: u8 = 0x01;
pub(super) const DATA: u8 = 0x02;
pub(super) const CONTINUE: u8 = 0x03;
pub(super) const CLOSE: u8 = 0x04;

/// Stream types carried by CONNECT.
pub(super) const TCP: u8 = 0x01;
pub(super) const UDP: u8 = 0x02;

/// CLOSE reasons, as the client in js/core/net-wisp.ts reads them: 0x02
/// is a clean end, everything else an error.
pub(super) mod reason {
    pub const UNSPECIFIED: u8 = 0x01;
    pub const VOLUNTARY: u8 = 0x02;
    pub const NETWORK: u8 = 0x03;
    pub const INVALID_INFO: u8 = 0x41;
    pub const UNREACHABLE: u8 = 0x42;
    pub const TIMEOUT: u8 = 0x43;
    pub const REFUSED: u8 = 0x44;
    pub const TRANSFER_TIMEOUT: u8 = 0x47;
    pub const BLOCKED: u8 = 0x48;
    pub const THROTTLED: u8 = 0x49;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Packet {
    Connect {
        stream_type: u8,
        port: u16,
        host: String,
    },
    Data(Bytes),
    Continue(u32),
    Close(u8),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub id: u32,
    pub packet: Packet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DecodeError {
    /// Shorter than its header or than the fixed part of its payload.
    Short,
    UnknownType(u8),
    /// A CONNECT hostname that is not UTF-8.
    Hostname,
}

pub(super) fn decode(raw: Bytes) -> Result<Frame, DecodeError> {
    if raw.len() < 5 {
        return Err(DecodeError::Short);
    }
    let id = u32::from_le_bytes([raw[1], raw[2], raw[3], raw[4]]);
    let payload = raw.slice(5..);
    let packet = match raw[0] {
        CONNECT => {
            if payload.len() < 3 {
                return Err(DecodeError::Short);
            }
            Packet::Connect {
                stream_type: payload[0],
                port: u16::from_le_bytes([payload[1], payload[2]]),
                host: std::str::from_utf8(&payload[3..])
                    .map_err(|_| DecodeError::Hostname)?
                    .to_owned(),
            }
        }
        DATA => Packet::Data(payload),
        CONTINUE => {
            if payload.len() < 4 {
                return Err(DecodeError::Short);
            }
            Packet::Continue(u32::from_le_bytes([
                payload[0], payload[1], payload[2], payload[3],
            ]))
        }
        // A CLOSE without its reason byte means "unspecified".
        CLOSE => Packet::Close(payload.first().copied().unwrap_or(reason::UNSPECIFIED)),
        other => return Err(DecodeError::UnknownType(other)),
    };
    Ok(Frame { id, packet })
}

pub(super) fn encode(id: u32, packet: &Packet) -> Bytes {
    let (kind, extra) = match packet {
        Packet::Connect { host, .. } => (CONNECT, 3 + host.len()),
        Packet::Data(data) => (DATA, data.len()),
        Packet::Continue(_) => (CONTINUE, 4),
        Packet::Close(_) => (CLOSE, 1),
    };
    let mut out = Vec::with_capacity(5 + extra);
    out.push(kind);
    out.extend_from_slice(&id.to_le_bytes());
    match packet {
        Packet::Connect {
            stream_type,
            port,
            host,
        } => {
            out.push(*stream_type);
            out.extend_from_slice(&port.to_le_bytes());
            out.extend_from_slice(host.as_bytes());
        }
        Packet::Data(data) => out.extend_from_slice(data),
        Packet::Continue(remaining) => out.extend_from_slice(&remaining.to_le_bytes()),
        Packet::Close(reason) => out.push(*reason),
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(id: u32, packet: Packet) -> Bytes {
        let raw = encode(id, &packet);
        assert_eq!(decode(raw.clone()).unwrap(), Frame { id, packet });
        raw
    }

    #[test]
    fn layout_matches_the_client() {
        // net-wisp.ts: [type][id u32 LE][stream type][port u16 LE][hostname]
        let raw = round_trip(
            0x01020304,
            Packet::Connect {
                stream_type: TCP,
                port: 443,
                host: "example.com".into(),
            },
        );
        assert_eq!(&raw[..5], &[CONNECT, 0x04, 0x03, 0x02, 0x01]);
        assert_eq!(&raw[5..8], &[TCP, 0xbb, 0x01]);
        assert_eq!(&raw[8..], b"example.com");

        let raw = round_trip(0, Packet::Continue(128));
        assert_eq!(&raw[..], &[CONTINUE, 0, 0, 0, 0, 128, 0, 0, 0]);
        let raw = round_trip(7, Packet::Close(reason::REFUSED));
        assert_eq!(&raw[..], &[CLOSE, 7, 0, 0, 0, 0x44]);
        let raw = round_trip(2, Packet::Data(Bytes::from_static(b"hello")));
        assert_eq!(&raw[5..], b"hello");
        round_trip(3, Packet::Data(Bytes::new()));
    }

    #[test]
    fn rejects_malformed_packets() {
        assert_eq!(decode(Bytes::from_static(&[DATA, 1, 0, 0])), Err(DecodeError::Short));
        assert_eq!(
            decode(Bytes::from_static(&[CONNECT, 1, 0, 0, 0, TCP, 80])),
            Err(DecodeError::Short)
        );
        assert_eq!(
            decode(Bytes::from_static(&[CONTINUE, 1, 0, 0, 0, 1, 2, 3])),
            Err(DecodeError::Short)
        );
        assert_eq!(
            decode(Bytes::from_static(&[0x05, 1, 0, 0, 0])),
            Err(DecodeError::UnknownType(0x05))
        );
        assert_eq!(
            decode(Bytes::from_static(&[CONNECT, 1, 0, 0, 0, TCP, 80, 0, 0xff, 0xfe])),
            Err(DecodeError::Hostname)
        );
        // A bare CLOSE reads as "unspecified", like the client's default.
        assert_eq!(
            decode(Bytes::from_static(&[CLOSE, 9, 0, 0, 0])).unwrap().packet,
            Packet::Close(reason::UNSPECIFIED)
        );
    }
}
