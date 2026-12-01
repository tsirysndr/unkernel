// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{
    Host,
    devices::{put, read32, read64},
    ram::Ram,
};
use anyhow::{Result, bail};
use std::{
    io::{self, Write},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use wasmtime::Val;

pub fn clock(h: &Host, id: u32) -> Result<u64> {
    Ok(match id {
        0 => SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),
        1..=3 => h.boot.elapsed().as_nanos(),
        _ => bail!("unknown clock {id}"),
    } as u64)
}

fn poll(
    h: &mut Host,
    b: &mut Ram<'_>,
    sub: usize,
    out: usize,
    count: usize,
    nout: usize,
) -> Result<i32> {
    if count == 0 {
        return Ok(28);
    }
    let mut subs = Vec::new();
    for i in 0..count {
        let p = sub + i * 48;
        let tag = b.read::<1>(p + 8)?[0];
        let arg = read32(b, p + 16)?;
        let mut deadline = 0;
        if tag == 0 {
            deadline = read64(b, p + 24)?;
            if b.read::<1>(p + 40)?[0] & 1 == 0 {
                deadline = clock(h, arg)?.saturating_add(deadline)
            }
        }
        subs.push((read64(b, p)?, tag, arg, deadline));
    }
    loop {
        h.pump(b)?;
        let mut n = 0u32;
        let mut wait = None::<Duration>;
        for &(user, tag, arg, deadline) in &subs {
            let mut err = 0u16;
            let mut bytes = 0u64;
            match tag {
                0 => {
                    let left = deadline.saturating_sub(clock(h, arg)?);
                    if left > 0 {
                        let d = Duration::from_nanos(left);
                        wait = Some(wait.map_or(d, |w| w.min(d)));
                        continue;
                    }
                }
                1 if arg == 0 => {
                    bytes = h.input.len() as u64;
                    if bytes == 0 {
                        continue;
                    }
                }
                2 if arg == 1 || arg == 2 => {}
                _ => err = 8,
            }
            let p = out + 32 * n as usize;
            put(b, p, &[0; 32])?;
            put(b, p, &user.to_le_bytes())?;
            put(b, p + 8, &err.to_le_bytes())?;
            b.put(p + 10, &[tag])?;
            put(b, p + 16, &bytes.to_le_bytes())?;
            n += 1;
        }
        if h.smp
            .as_ref()
            .is_some_and(|m| m.generic && m.freeze.active())
            || n != 0
            || h.irq.map(|p| b.word(p)).transpose()?.unwrap_or(0) != 0
        {
            put(b, nout, &n.to_le_bytes())?;
            return Ok(0);
        }
        h.wait(wait)?;
    }
}

pub fn call(name: &str, h: &mut Host, b: &mut Ram<'_>, params: &[Val]) -> Result<i32> {
    let arg = |i: usize| -> usize { params[i].unwrap_i32() as u32 as usize };
    match name {
        "clock_time_get" => {
            if arg(0) > 3 {
                return Ok(28);
            }
            h.pump(b)?;
            b.timestamp(arg(2), clock(h, arg(0) as u32)?)?
        }
        "random_get" => {
            let range = b.range(arg(0), arg(1))?;
            for p in range.clone().step_by(4096) {
                let mut tmp = [0; 4096];
                let n = (range.end - p).min(tmp.len());
                getrandom::fill(&mut tmp[..n]).map_err(|e| anyhow::anyhow!("{e}"))?;
                b.put(p, &tmp[..n])?
            }
        }
        "args_sizes_get" => {
            put(b, arg(0), &(h.args.len() as u32).to_le_bytes())?;
            put(
                b,
                arg(1),
                &(h.args.iter().map(|a| a.len() + 1).sum::<usize>() as u32).to_le_bytes(),
            )?;
        }
        "args_get" => {
            let mut p = arg(1);
            for (i, a) in h.args.iter().enumerate() {
                put(b, arg(0) + 4 * i, &(p as u32).to_le_bytes())?;
                put(b, p, a.as_bytes())?;
                p += a.len();
                put(b, p, &[0])?;
                p += 1;
            }
        }
        "fd_write" | "fd_read" => {
            let fd = arg(0);
            let mut total = 0u32;
            for i in 0..arg(2) {
                let p = arg(1) + 8 * i;
                let addr = read32(b, p)? as usize;
                let len = read32(b, p + 4)? as usize;
                b.range(addr, len)?;
                let n = match (name, fd) {
                    ("fd_write", 1) => {
                        io::stdout().write_all(&b.bytes(addr, len)?)?;
                        io::stdout().flush()?;
                        len
                    }
                    ("fd_write", 2) => {
                        io::stderr().write_all(&b.bytes(addr, len)?)?;
                        len
                    }
                    ("fd_read", 0) => {
                        let n = len.min(h.input.len());
                        b.put(addr, &h.input.drain(..n).collect::<Vec<_>>())?;
                        n
                    }
                    ("fd_read", 4) if h.init_pos.is_some() => {
                        let pos = h.init_pos.as_mut().unwrap();
                        let n = len.min(h.initrd.len() - *pos);
                        b.put(addr, &h.initrd[*pos..*pos + n])?;
                        *pos += n;
                        n
                    }
                    _ => return Ok(8),
                };
                total += n as u32;
                if n < len {
                    break;
                }
            }
            put(b, arg(3), &total.to_le_bytes())?;
            if fd == 0 && total == 0 {
                return Ok(6);
            }
        }
        "fd_prestat_get" => {
            if arg(0) != 3 {
                return Ok(8);
            }
            put(b, arg(1), &[0, 0, 0, 0, 1, 0, 0, 0])?
        }
        "fd_prestat_dir_name" => {
            if arg(0) != 3 {
                return Ok(8);
            }
            if arg(2) < 1 {
                return Ok(28);
            }
            put(b, arg(1), b"/")?
        }
        "path_open" => {
            if arg(0) != 3 {
                return Ok(8);
            }
            let path = b.bytes(arg(2), arg(3))?;
            if h.initrd.is_empty() || !matches!(path.as_ref(), b"initrd" | b"/initrd" | b"./initrd")
            {
                return Ok(44);
            }
            h.init_pos = Some(0);
            put(b, arg(8), &4u32.to_le_bytes())?
        }
        "fd_filestat_get" => {
            if arg(0) != 4 || h.init_pos.is_none() {
                return Ok(8);
            }
            let p = arg(1);
            put(b, p, &[0; 64])?;
            b.put(p + 16, &[4])?;
            put(b, p + 24, &1u64.to_le_bytes())?;
            put(b, p + 32, &(h.initrd.len() as u64).to_le_bytes())?
        }
        "fd_close" => {
            if arg(0) != 4 || h.init_pos.take().is_none() {
                return Ok(8);
            }
        }
        "poll_oneoff" => return poll(h, b, arg(0), arg(1), arg(2), arg(3)),
        "sched_yield" => {
            h.pump(b)?;
            std::thread::yield_now()
        }
        "proc_exit" => {
            h.exit = Some(arg(0) as u8);
            bail!("guest exited")
        }
        _ => bail!("unimplemented WASI import {name}"),
    }
    Ok(0)
}
