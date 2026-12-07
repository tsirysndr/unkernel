// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Host, ram::Ram};
use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Write},
    path::Path,
    time::{Duration, Instant},
};

const MAGIC: &[u8; 9] = b"KWNATIVE\x02";
const HOST_MAGIC: &[u8; 9] = b"KWNATIVE\x03";
const CHUNK: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
struct State {
    kernel: [u8; 32],
    initrd: [u8; 32],
    args: Vec<String>,
    cpus: u32,
    ram_bytes: u64,
    disks: usize,
    elapsed_ns: u64,
    input: VecDeque<u8>,
    console_size: u32,
    init_pos: Option<usize>,
}

// Called synchronously from wasm_snapshot_point. The guest has claimed every
// secondary CPU and parked its tasks; RAM contains their restart contexts.
pub(crate) fn save(
    h: &Host,
    ram: &Ram<'_>,
    path: &Path,
    cpus: Option<&[crate::freeze::Cpu]>,
) -> Result<()> {
    let m = h.smp.as_ref().context("missing shared memory")?;
    let state = State {
        kernel: h.checkpoint_kernel,
        initrd: Sha256::digest(&h.initrd).into(),
        args: h.args.clone(),
        cpus: m.count,
        ram_bytes: ram.len() as u64,
        disks: h.disks.len(),
        elapsed_ns: h.boot.elapsed().as_nanos() as u64,
        input: h.input.clone(),
        console_size: h.console_size,
        init_pos: h.init_pos,
    };
    let (magic, meta) = if let Some(cpus) = cpus {
        (HOST_MAGIC, postcard::to_allocvec(&(state, cpus))?)
    } else {
        (MAGIC, postcard::to_allocvec(&state)?)
    };
    crate::checkpoint::publish(path, magic, &meta, |out| {
        for at in (0..ram.len()).step_by(CHUNK) {
            out.write_all(&ram.bytes(at, CHUNK.min(ram.len() - at))?)?;
        }
        for disk in &h.disks {
            disk.save_overlay(out, path)?;
        }
        crate::checkpoint::save_transport(h, out)
    })
}

pub(crate) fn point(h: &mut Host, ram: &Ram<'_>, errno: i32, blocker: usize) -> i64 {
    if !std::mem::take(&mut h.park_requested) {
        return -16;
    }
    let refused = || {
        let text = ram.bytes(blocker, 64).unwrap_or_default();
        let name = text.split(|&c| c == 0).next().unwrap_or_default();
        anyhow::anyhow!(
            "guest could not park all CPUs and tasks (errno {errno}, {})",
            String::from_utf8_lossy(name)
        )
    };
    let mut failed = false;
    if let Some(branch) = h.branch_requested.take() {
        let result = if errno != 0 {
            Err(refused())
        } else {
            save(h, ram, &branch.destination, None)
        };
        failed = result.is_err();
        let _ = branch.reply.send(result);
    }
    if std::mem::take(&mut h.save_requested)
        && let Some(path) = h.checkpoint.save.as_deref()
    {
        let result = if errno != 0 {
            Err(refused())
        } else {
            save(h, ram, path, None)
        };
        match result {
            Ok(()) => h.checkpoint.save = None,
            Err(e) => {
                failed = true;
                eprintln!("Could not save checkpoint: {e:#}");
            }
        }
    }
    if failed && errno == 0 { -5 } else { 0 }
}

pub(crate) fn restore(h: &mut Host, path: &Path) -> Result<()> {
    let m = h.smp.as_ref().context("missing shared RAM")?;
    let mut input = GzDecoder::new(File::open(path)?);
    let (state, cpus): (State, Vec<crate::freeze::Cpu>) = if m.generic {
        crate::checkpoint::read_state(&mut input, HOST_MAGIC)?
    } else {
        (crate::checkpoint::read_state(&mut input, MAGIC)?, vec![])
    };
    let generic = m.generic;
    ensure!(
        state.cpus == m.count,
        "checkpoint vCPU count mismatch (saved {}, requested {})",
        state.cpus,
        m.count
    );
    ensure!(
        state.kernel == h.checkpoint_kernel
            && state.initrd == <[u8; 32]>::from(Sha256::digest(&h.initrd))
            && state.args == h.args,
        "checkpoint kernel, command line or initrd mismatch"
    );
    let mut ram = Ram::Shared(m.memory.data());
    ensure!(
        state.ram_bytes == ram.len() as u64 && state.disks == h.disks.len(),
        "checkpoint RAM size or disk count mismatch"
    );
    ensure!(
        state.init_pos.is_none_or(|pos| pos <= h.initrd.len()),
        "invalid checkpoint initrd position"
    );
    let mut buf = vec![0; CHUNK];
    for at in (0..ram.len()).step_by(CHUNK) {
        let len = CHUNK.min(ram.len() - at);
        input.read_exact(&mut buf[..len])?;
        ram.put(at, &buf[..len])?;
    }
    for disk in &mut h.disks {
        disk.restore_overlay(&mut input)?;
    }

    if !generic {
        ram.set_word(h.irq.context("missing primary IRQ word")?, 0)?;
    }
    crate::checkpoint::restore_transport(h, &mut input)?;
    h.boot = Instant::now()
        .checked_sub(Duration::from_nanos(state.elapsed_ns))
        .context("invalid guest uptime")?;
    h.input = state.input;
    h.console_size = state.console_size;
    h.resized = true;
    h.init_pos = state.init_pos;
    if generic {
        ensure!(
            cpus.iter().filter(|c| c.id == 0).count() == 1,
            "checkpoint has no unique primary CPU"
        );
        let mut ids = std::collections::HashSet::new();
        ensure!(
            cpus.iter().all(|cpu| cpu.id >= 0
                && (cpu.id as u32) < state.cpus
                && ids.insert(cpu.id)
                && (cpu.id == 0) == cpu.idle.is_none()),
            "invalid CPU set in checkpoint"
        );
        for cpu in cpus {
            if cpu.id == 0 {
                h.restore_cpu = Some(cpu);
            } else {
                let idle = cpu
                    .idle
                    .context("secondary checkpoint lacks an idle thread")?;
                ensure!(
                    crate::smp::start_with_state(h, cpu.id, idle, Some(cpu))? == 0,
                    "could not restore secondary CPU"
                );
            }
        }
    } else {
        h.resume_smp = true;
    }
    Ok(())
}
