// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Host, Ram, stats::JitStats};
use anyhow::{Context, Result, ensure};
use std::{collections::HashMap, time::Instant};
use wasmtime::{Caller, Extern, Func, Linker, Module, Ref, Table};

// Wasmtime retains instantiated code until the Store is dropped. Reuse
// identical kwemu regions (their state lives in RAM and call arguments) and
// bound distinct instances over the lifetime of each CPU, including evictions.
const MAX_INSTANCES: usize = 4096;
const MAX_SOURCE_BYTES: usize = 16 << 20;

#[derive(Default)]
pub struct Jit {
    pub enabled: bool,
    pub stats: Option<JitStats>,
    pub emit_buffer: Option<i64>,
    originals: HashMap<u32, Func>,
    compiled: HashMap<Vec<u8>, Func>,
    instances: usize,
    source_bytes: usize,
    warned: bool,
    active: bool,
}

impl Jit {
    pub fn new(enabled: bool, stats: Option<JitStats>, cpu: i32) -> Self {
        if let Some(report) = &stats {
            report.update(cpu, |_| {});
        }
        Self {
            enabled,
            stats,
            ..Self::default()
        }
    }
}

fn table(c: &mut Caller<Host>) -> Option<Table> {
    c.get_export("__indirect_function_table")?.into_table()
}

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap(
        "unkernel",
        "kw_host_jit_caps",
        |mut c: Caller<Host>| -> i32 {
            if let Some(report) = &c.data().jit.stats {
                report.update(c.data().cpu, |s| s.requested = true);
            }
            if !c.data().jit.enabled || table(&mut c).is_none() {
                return 0;
            }
            let ty = if let Some(machine) = &c.data().smp {
                machine.memory.ty()
            } else if let Some(memory) = c.data().memory {
                memory.ty(&c)
            } else {
                return 0;
            };
            // Available, memory32, shared, env.table, fixed-width SIMD.
            1 | (i32::from(!ty.is_64()) << 1) | (i32::from(ty.is_shared()) << 3) | 16 | 32
        },
    )?;
    linker.func_wrap(
        "unkernel",
        "kw_host_jit_compile",
        |mut c: Caller<Host>, ptr: i64, len: i64, slot: u32, _flags: u32| -> i32 {
            let start = c.data().jit.stats.as_ref().map(|_| Instant::now());
            let result = install(&mut c, ptr, len, slot);
            if start.is_some() && result.is_ok() {
                c.data_mut().jit.emit_buffer = Some(ptr);
            }
            let host = c.data();
            if let (Some(report), Some(start)) = (&host.jit.stats, start) {
                report.update(host.cpu, |s| {
                    s.install_time += start.elapsed();
                    match &result {
                        Ok(reused) => {
                            s.installed += 1;
                            s.reused += u64::from(*reused);
                            s.live = host.jit.originals.len();
                            s.peak_live = s.peak_live.max(s.live);
                        }
                        Err(_) => s.failed += 1,
                    }
                });
            }
            match result {
                Ok(_) => 0,
                Err(e) => {
                    if !c.data().jit.warned {
                        eprintln!("CPU {} guest JIT declined a region: {e:#}", c.data().cpu);
                        c.data_mut().jit.warned = true;
                    }
                    -1
                }
            }
        },
    )?;
    linker.func_wrap(
        "unkernel",
        "kw_host_jit_free",
        |mut c: Caller<Host>, slot: u32| -> wasmtime::Result<()> {
            if let Some(&original) = c.data().jit.originals.get(&slot) {
                let table =
                    table(&mut c).ok_or_else(|| wasmtime::Error::msg("missing kernel table"))?;
                table.set(&mut c, slot.into(), Ref::Func(Some(original)))?;
                c.data_mut().jit.originals.remove(&slot);
                let host = c.data();
                if let Some(report) = &host.jit.stats {
                    report.update(host.cpu, |s| {
                        s.freed += 1;
                        s.live = host.jit.originals.len();
                    });
                }
            }
            Ok(())
        },
    )?;
    Ok(())
}

fn install(c: &mut Caller<Host>, ptr: i64, len: i64, slot: u32) -> Result<bool> {
    ensure!(c.data().jit.enabled && slot != 0, "invalid JIT request");
    let table = table(c).context("missing kernel table")?;
    let Some(Ref::Func(Some(original))) = table.get(&mut *c, slot.into()) else {
        anyhow::bail!("invalid JIT slot {slot}")
    };
    let ptr = usize::try_from(ptr)?;
    let len = usize::try_from(len)?;
    ensure!(
        (1..=32768).contains(&len),
        "invalid kwemu emit buffer length"
    );
    let (memory, bytes) = if let Some(machine) = &c.data().smp {
        let ram = Ram::Shared(machine.memory.data());
        (
            Extern::SharedMemory(machine.memory.clone()),
            ram.bytes(ptr, len)?.into_owned(),
        )
    } else {
        let mem = c.data().memory.context("missing RAM")?;
        let mut bytes = vec![0; len];
        mem.read(&*c, ptr, &mut bytes)?;
        (Extern::Memory(mem), bytes)
    };
    let (f, reused) = if let Some(&f) = c.data().jit.compiled.get(&bytes) {
        (f, true)
    } else {
        let jit = &c.data().jit;
        ensure!(
            jit.instances < MAX_INSTANCES && jit.source_bytes + len <= MAX_SOURCE_BYTES,
            "per-CPU compiled code limit reached"
        );
        let module = Module::from_binary(c.engine(), &bytes)?;
        let mut linker = Linker::new(c.engine());
        linker.define(&*c, "env", "memory", memory)?;
        linker.define(&*c, "env", "table", table)?;
        // A failed start or export check can also leave a store-owned instance.
        c.data_mut().jit.instances += 1;
        c.data_mut().jit.source_bytes += len;
        let instance = linker.instantiate(&mut *c, &module)?;
        let f = *instance
            .get_typed_func::<(i64, i64, i64, i64), i64>(&mut *c, "f")?
            .func();
        c.data_mut().jit.compiled.insert(bytes, f);
        (f, false)
    };
    table.set(&mut *c, slot.into(), Ref::Func(Some(f)))?;
    c.data_mut().jit.originals.entry(slot).or_insert(original);
    if !c.data().jit.active {
        eprintln!("CPU {} guest JIT active", c.data().cpu);
        c.data_mut().jit.active = true;
    }
    Ok(reused)
}
