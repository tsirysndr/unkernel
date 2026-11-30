// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Host, Ram};
use anyhow::{Context, Result};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use wasmtime::{Instance, Store};

/// Host-side counters for one guest CPU. An installation can reuse code
/// already compiled in this CPU's Wasmtime store.
#[derive(Clone, Copy, Debug, Default)]
pub struct JitCounters {
    pub requested: bool,
    pub installed: u64,
    pub reused: u64,
    pub failed: u64,
    pub freed: u64,
    pub live: usize,
    pub peak_live: usize,
    pub install_time: Duration,
    pub guest: Option<GuestCounters>,
}

/// A live report, including counters from workers still running at shutdown.
#[derive(Clone, Default)]
pub struct JitStats(Arc<Mutex<BTreeMap<i32, JitCounters>>>);

impl JitStats {
    pub(crate) fn update(&self, cpu: i32, f: impl FnOnce(&mut JitCounters)) {
        f(self.0.lock().unwrap().entry(cpu).or_default());
    }

    pub fn snapshot(&self) -> BTreeMap<i32, JitCounters> {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GuestCounters {
    pub retired: u64,
    pub compiled: u64,
    pub handbacks: u64,
    pub blocks: u64,
    pub block_insns: u64,
    pub decoded: u64,
    pub slow_lookups: u64,
    pub revalidated: u64,
    pub resets: u64,
    pub entries: u64,
    pub exit_handbacks: u64,
    pub region_side_exits: u64,
    pub side_exits: u64,
    pub direct: u64,
    pub indirect: u64,
    pub stops: u64,
}

/// The guest has returned to its host on this CPU. Its 32 KiB emit buffer
/// can now serve as scratch space for the optional kwemu debug exports.
pub(crate) fn collect(store: &mut Store<Host>, instance: Instance) {
    let Some(buffer) = store.data().jit.emit_buffer else {
        return;
    };
    let Ok(debug) = instance.get_typed_func::<(i64, i64), ()>(&mut *store, "kw_debug_stats") else {
        return;
    };
    let Ok(owner) = instance.get_typed_func::<i64, i64>(&mut *store, "kw_debug_cpu_of_jit_buf")
    else {
        return;
    };
    let mut read = || -> Result<GuestCounters> {
        let cpu = owner.call(&mut *store, buffer)?;
        debug.call(&mut *store, (cpu, buffer))?;
        let shared = store
            .data()
            .smp
            .as_ref()
            .map(|machine| machine.memory.clone());
        let ram = if let Some(shared) = &shared {
            Ram::Shared(shared.data())
        } else {
            let memory = store.data().memory.context("missing guest memory")?;
            Ram::Private(memory.data_mut(&mut *store))
        };
        let cpu = usize::try_from(cpu)?;
        let buffer = usize::try_from(buffer)?;
        // include/kw_emu.h (kw_cpu.icount) and src/emu/kwemu.zig (Stats).
        let retired =
            u64::from_le_bytes(ram.read(cpu.checked_add(32).context("invalid CPU pointer")?)?);
        let word = |index: usize| -> Result<u64> {
            let offset = buffer
                .checked_add(index * 8)
                .context("invalid statistics buffer")?;
            Ok(u64::from_le_bytes(ram.read(offset)?))
        };
        const COMPILED: usize = 11 + 192;
        const EXITS: usize = COMPILED + 2 + 192 + 40;
        Ok(GuestCounters {
            retired,
            compiled: word(COMPILED)?,
            handbacks: word(COMPILED + 1)?,
            blocks: word(4)?,
            block_insns: word(5)?,
            decoded: word(2)?,
            slow_lookups: word(0)?,
            revalidated: word(1)?,
            resets: word(3)?,
            entries: word(EXITS)?,
            exit_handbacks: word(EXITS + 1)?,
            region_side_exits: word(EXITS + 25)?,
            side_exits: word(EXITS + 2)?,
            direct: word(EXITS + 3)?,
            indirect: word(EXITS + 4)?,
            stops: word(EXITS + 24)?,
        })
    };
    match read() {
        Ok(counters) => {
            let h = store.data();
            if let Some(stats) = &h.jit.stats {
                stats.update(h.cpu, |s| s.guest = Some(counters));
            }
        }
        Err(e) => eprintln!("CPU {} kwemu counters unavailable: {e:#}", store.data().cpu),
    }
}
