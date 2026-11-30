// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, ensure};
use std::fs::File;
use std::os::unix::fs::FileExt;

use crate::ram::Ram;

pub fn read32(b: &Ram<'_>, p: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(b.read(p)?))
}
pub fn read64(b: &Ram<'_>, p: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(b.read(p)?))
}
pub fn put(b: &mut Ram<'_>, p: usize, data: &[u8]) -> Result<()> {
    b.put(p, data)
}

pub struct Disk {
    pub file: File,
    pub size: u64,
    pub readonly: bool,
}

pub fn block_submit(b: &mut Ram<'_>, disks: &[Disk], p: usize) -> Result<i32> {
    ensure!(p <= b.len().saturating_sub(32), "invalid kwblk request");
    let Some(disk) = disks.get(read32(b, p)? as usize) else {
        return Ok(-19);
    };
    let op = read32(b, p + 4)?;
    if op == 2 {
        return Ok(if disk.readonly || disk.file.sync_data().is_ok() {
            0
        } else {
            -5
        });
    }
    if op > 1 {
        return Ok(-95);
    }
    if op == 1 && disk.readonly {
        return Ok(-30);
    }
    let Some(mut off) = read64(b, p + 8)?.checked_mul(512) else {
        return Ok(-5);
    };
    let bytes = read64(b, p + 16)?;
    if off.checked_add(bytes).is_none_or(|end| end > disk.size) {
        return Ok(-5);
    }
    let mut segments = Vec::new();
    let mut total = 0u64;
    for i in 0..read32(b, p + 24)? as usize {
        let q = p + 32 + 16 * i;
        let addr = usize::try_from(read64(b, q)?)?;
        let len = usize::try_from(read64(b, q + 8)?)?;
        let end = addr.checked_add(len).context("invalid segment size")?;
        ensure!(end <= b.len(), "kwblk segment outside RAM");
        total = total
            .checked_add(len as u64)
            .context("kwblk length overflow")?;
        segments.push(addr..end);
    }
    if total != bytes {
        return Ok(-5);
    }
    for seg in segments {
        let n = seg.len();
        let result = if op == 0 {
            match &mut *b {
                Ram::Private(ram) => disk.file.read_exact_at(&mut ram[seg], off),
                Ram::Shared(_) => {
                    let mut tmp = vec![0; n];
                    let result = disk.file.read_exact_at(&mut tmp, off);
                    if result.is_ok() {
                        b.put(seg.start, &tmp)?
                    }
                    result
                }
            }
        } else {
            disk.file.write_all_at(&b.bytes(seg.start, n)?, off)
        };
        if result.is_err() {
            return Ok(-5);
        }
        off += n as u64;
    }
    Ok(0)
}
