// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, ensure};
use unkernel_disk::Disk;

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

pub fn block_submit(b: &mut Ram<'_>, disks: &mut [Disk], p: usize) -> Result<i32> {
    ensure!(p <= b.len().saturating_sub(32), "invalid kwblk request");
    let Some(disk) = disks.get_mut(read32(b, p)? as usize) else {
        return Ok(-19);
    };
    let op = read32(b, p + 4)?;
    if op == 2 {
        return Ok(if disk.flush().is_ok() { 0 } else { -5 });
    }
    if op > 1 {
        return Ok(-95);
    }
    if op == 1 && disk.readonly() {
        return Ok(-30);
    }
    let Some(mut off) = read64(b, p + 8)?.checked_mul(512) else {
        return Ok(-5);
    };
    let bytes = read64(b, p + 16)?;
    if off.checked_add(bytes).is_none_or(|end| end > disk.size()) {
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
                Ram::Private(ram) => disk.read(&mut ram[seg], off),
                Ram::Shared(_) => {
                    let mut tmp = vec![0; n];
                    let result = disk.read(&mut tmp, off);
                    if result.is_ok() {
                        b.put(seg.start, &tmp)?
                    }
                    result
                }
            }
        } else {
            disk.write(&b.bytes(seg.start, n)?, off)
        };
        if result.is_err() {
            return Ok(-5);
        }
        off += n as u64;
    }
    Ok(0)
}

/// kwserial exposes four tty ports. Port zero is a bounded host loopback.
#[derive(Default)]
pub struct Serial {
    open: bool,
    rx: std::collections::VecDeque<u8>,
    events: u32,
    blocked: bool,
}

impl Serial {
    pub fn call(&mut self, name: &str, b: &mut Ram<'_>, args: &[wasmtime::Val]) -> Result<i64> {
        if name == "wasm_driver_serial_init" {
            return Ok(4);
        }
        if args[0].unwrap_i32() != 0 {
            return Ok(if name == "wasm_driver_serial_open" {
                -19
            } else {
                0
            });
        }
        match name {
            "wasm_driver_serial_open" | "wasm_driver_serial_close" => {
                *self = Self {
                    open: name.ends_with("_open"),
                    ..Default::default()
                };
                Ok(0)
            }
            "wasm_driver_serial_status" => Ok(i64::from(48 | std::mem::take(&mut self.events))),
            "wasm_driver_serial_config" | "wasm_driver_serial_set_signals" => Ok(0),
            "wasm_driver_serial_read" | "wasm_driver_serial_write" => {
                let addr = args[1]
                    .i64()
                    .map(|n| n as usize)
                    .unwrap_or_else(|| args[1].unwrap_i32() as u32 as usize);
                let n = args[2].unwrap_i32() as u32 as usize;
                if name.ends_with("_write") {
                    if !self.open {
                        return Ok(n as i64);
                    }
                    let used = n.min(4096 - self.rx.len());
                    self.rx.extend(b.bytes(addr, used)?.iter().copied());
                    self.blocked |= used < n;
                    if used > 0 {
                        self.events |= 1 << 8;
                    }
                    Ok(used as i64)
                } else {
                    let used = n.min(self.rx.len());
                    b.put(addr, &self.rx.make_contiguous()[..used])?;
                    self.rx.drain(..used);
                    if used > 0 && std::mem::take(&mut self.blocked) {
                        self.events |= 1 << 9;
                    }
                    Ok(used as i64)
                }
            }
            _ => anyhow::bail!("unknown serial import {name}"),
        }
    }

    pub fn needs_irq(&self) -> bool {
        self.events != 0
    }
}

pub struct Framebuffer {
    addr: usize,
    width: usize,
    height: usize,
    stride: usize,
}
impl Framebuffer {
    pub fn attach(b: &Ram<'_>, args: &[wasmtime::Val]) -> Result<Option<Self>> {
        let addr = usize::try_from(args[0].unwrap_i64())?;
        if addr == 0 {
            return Ok(None);
        }
        let width = usize::try_from(args[1].unwrap_i32())?;
        let height = usize::try_from(args[2].unwrap_i32())?;
        let stride = usize::try_from(args[3].unwrap_i32())?;
        ensure!(
            args[4].unwrap_i32().to_le_bytes() == *b"XR24" && stride >= width * 4,
            "invalid guest framebuffer mode"
        );
        b.range(
            addr,
            stride
                .checked_mul(height)
                .context("framebuffer dimensions overflow")?,
        )?;
        Ok(Some(Self {
            addr,
            width,
            height,
            stride,
        }))
    }
    pub fn capture(&self, b: &Ram<'_>, path: &std::path::Path) -> Result<()> {
        use std::io::Write;
        let mut out = std::io::BufWriter::new(std::fs::File::create_new(path)?);
        write!(out, "P6\n{} {}\n255\n", self.width, self.height)?;
        let mut row = Vec::with_capacity(self.width * 3);
        for y in 0..self.height {
            row.clear();
            for x in b
                .bytes(self.addr + y * self.stride, self.width * 4)?
                .chunks_exact(4)
            {
                row.extend_from_slice(&[x[2], x[1], x[0]]);
            }
            out.write_all(&row)?;
        }
        out.flush()?;
        Ok(())
    }
}
