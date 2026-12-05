// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Result, ensure};

fn option(payload: &mut Vec<u8>, tag: u8, value: &[u8]) -> Result<()> {
    payload.push(tag);
    payload.extend(u16::try_from(value.len())?.to_le_bytes());
    payload.extend(value);
    Ok(())
}
pub fn open(args: &[&str], port: Option<u16>) -> Result<Vec<u8>> {
    let mut body = vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    if let Some(port) = port {
        option(&mut body, 0x86, &port.to_le_bytes())?
    } else {
        for arg in args {
            option(&mut body, 0x83, arg.as_bytes())?
        }
        option(&mut body, 0x85, &[])?;
        option(&mut body, 7, b"root")?;
    }
    envelope(body)
}

pub fn rex(dial: bool) -> Result<Vec<u8>> {
    let mut body = vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    option(&mut body, 0x8b, &[u8::from(dial)])?;
    envelope(body)
}

fn envelope(body: Vec<u8>) -> Result<Vec<u8>> {
    let mut result = vec![1, 0];
    result.extend(u16::try_from(body.len())?.to_le_bytes());
    result.extend(body);
    Ok(result)
}

/// Construct a kwtty v1 process request. An empty USER selects the guest default.
pub fn process(
    args: &[String],
    user: &str,
    cwd: Option<&str>,
    size: Option<u32>,
    detach: Option<&str>,
    attach: Option<&str>,
) -> Result<Vec<u8>> {
    let mut body = vec![1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    if let Some(size) = size {
        body[2..4].copy_from_slice(&((size >> 16) as u16).to_le_bytes());
        body[4..6].copy_from_slice(&(size as u16).to_le_bytes());
    } else {
        option(&mut body, 0x85, &[])?;
    }
    if let Some(id) = attach {
        option(&mut body, 0x89, id.as_bytes())?;
        option(&mut body, 0x8a, &[])?;
    } else {
        option(&mut body, 0x87, user.as_bytes())?;
        for arg in args {
            option(&mut body, 0x83, arg.as_bytes())?;
        }
        if let Some(dir) = cwd {
            option(&mut body, 0x84, dir.as_bytes())?;
        }
        if let Some(id) = detach {
            let mut value = vec![0; 4];
            value.extend(id.as_bytes());
            option(&mut body, 0x88, &value)?;
        }
    }
    envelope(body)
}
pub fn frame(buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    if buf.len() < 4 {
        return None;
    }
    let n = usize::from(u16::from_le_bytes([buf[2], buf[3]])) + 4;
    if n > buf.len() {
        return None;
    }
    let frame: Vec<_> = buf.drain(..n).collect();
    Some((frame[0], frame[4..].to_vec()))
}
pub fn opened(kind: u8, body: &[u8]) -> Result<()> {
    ensure!(
        kind == 1 && body.len() >= 14,
        "kwtty: {}",
        String::from_utf8_lossy(body)
    );
    Ok(())
}
