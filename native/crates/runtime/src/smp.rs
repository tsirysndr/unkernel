// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Host, instantiate, ram::Ram, scheduler};
use anyhow::{Context, Result, ensure};
use std::{
    sync::{Arc, OnceLock},
    thread,
};
use wasmtime::{Module, SharedMemory, Store};

/// Each CPU owns a Store and instance. Only the immutable compiled module,
/// the kernel's RAM, and the machine's termination result cross threads.
pub struct Machine {
    pub module: Module,
    pub memory: SharedMemory,
    pub count: u32,
    pub(crate) generic: bool,
    pub(crate) freeze: crate::freeze::Rendezvous,
    pub(super) wake: crate::Wake,
    pub result: OnceLock<Result<u8, String>>,
}

impl Machine {
    pub fn stop(&self, result: Result<u8, String>) {
        if self.result.set(result).is_ok() {
            self.freeze.cancel();
            self.module.engine().increment_epoch();
            let _ = self.wake.notify(1 << 26);
        }
    }
}

pub fn start(h: &mut Host, cpu: i32, idle: i64) -> Result<i32> {
    start_with_state(h, cpu, idle, None)
}
pub(crate) fn start_with_state(
    h: &mut Host,
    cpu: i32,
    idle: i64,
    state: Option<crate::freeze::Cpu>,
) -> Result<i32> {
    let machine = h.smp.as_ref().context("CPU start on unshared RAM")?.clone();
    if h.cpu != 0 {
        return Ok(-38);
    }
    if cpu <= 0 || cpu as u32 >= machine.count {
        return Ok(-22);
    }
    if !h.started.insert(cpu) {
        return Ok(-16);
    }
    let flag = h.init_flag.context("missing data initialization flag")?;
    ensure!(
        flag != 0 && Ram::Shared(machine.memory.data()).word(flag)? == 2,
        "refusing to reinitialize live kernel RAM"
    );
    let mut worker = Host::empty(h.boot);
    worker.cpu = cpu;
    worker.restore_cpu = state;
    worker.resume_smp = h.resume_smp;
    worker.jit = crate::jit::Jit::new(h.jit.enabled, h.jit.stats.clone(), cpu);
    worker.smp = Some(Arc::clone(&machine));
    worker.init_flag = Some(flag);
    let thread = thread::Builder::new()
        .name(format!("unkernel-cpu-{cpu}"))
        .spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<u8> {
                    let mut store = Store::new(machine.module.engine(), worker);
                    let instance = instantiate(&mut store, &machine.module, 0)?;
                    let result = scheduler::run(&mut store, instance, Some(idle));
                    if result.is_ok() || store.data().exit.is_some() {
                        crate::stats::collect(&mut store, instance);
                    }
                    if let Some(code) = store.data().exit {
                        return Ok(code);
                    }
                    result?;
                    anyhow::bail!("secondary entry returned")
                }));
            let result = match result {
                Ok(r) => r.map_err(|e| format!("CPU {cpu}: {e:#}")),
                Err(_) => Err(format!("CPU {cpu} host thread panicked")),
            };
            machine.stop(result);
        });
    if thread.is_err() {
        h.started.remove(&cpu);
        return Ok(-11);
    }
    Ok(0)
}
