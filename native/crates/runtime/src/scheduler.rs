// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Host, prepare::STACK_MEMORY};
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;
use wasmtime::{Caller, Instance, Linker, Store, TypedFunc};

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub(crate) enum Entry {
    #[default]
    Start,
    Secondary(i64),
    Fork(i64, i64),
    Resume,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Parked {
    entry: Entry,
    pub(crate) stack: Vec<u8>,
}

struct Switch {
    prev: i64,
    next: i64,
    fresh: bool,
    dead: bool,
}

#[derive(Default)]
pub struct Scheduler {
    pub(crate) parked: HashMap<i64, Parked>,
    pending: Option<Switch>,
    pub(crate) resuming: Option<i64>,
    unwind: Option<TypedFunc<i32, ()>>,
    stop_rewind: Option<TypedFunc<(), ()>>,
}

impl Scheduler {
    pub fn drop_stack(&mut self, task: i64) {
        self.parked.remove(&task);
    }
}

pub fn link(linker: &mut Linker<Host>) -> Result<()> {
    linker.func_wrap(
        "unkernel",
        "wasm_switch_to",
        |mut c: Caller<Host>,
         prev: i64,
         next: i64,
         fresh: i32,
         dead: i32|
         -> wasmtime::Result<i64> {
            if fresh == -1 && dead == -1 && prev == 0 && next == 0 {
                if std::mem::take(&mut c.data_mut().poll_rewind) {
                    let stop = c.data().scheduler.stop_rewind.clone().unwrap();
                    stop.call(&mut c, ())?;
                } else if c.data().smp.as_ref().is_some_and(|m| m.freeze.active()) {
                    c.data_mut().poll_unwind = true;
                    let unwind = c.data().scheduler.unwind.clone().unwrap();
                    unwind.call(&mut c, 0)?;
                }
                return Ok(0);
            }
            let sched = &mut c.data_mut().scheduler;
            if let Some(from) = sched.resuming.take() {
                sched
                    .stop_rewind
                    .clone()
                    .ok_or_else(|| wasmtime::Error::msg("missing rewind export"))?
                    .call(&mut c, ())?;
                return Ok(from);
            }
            sched.pending = Some(Switch {
                prev,
                next,
                fresh: fresh != 0,
                dead: dead != 0,
            });
            sched
                .unwind
                .clone()
                .ok_or_else(|| wasmtime::Error::msg("missing unwind export"))?
                .call(&mut c, 0)?;
            Ok(0)
        },
    )?;
    Ok(())
}

pub fn run(store: &mut Store<Host>, instance: Instance, idle: Option<i64>) -> Result<()> {
    let stack_mem = instance
        .get_memory(&mut *store, STACK_MEMORY)
        .context("missing native stack memory; prepare the kernel first")?;
    let stop = instance.get_typed_func::<(), ()>(&mut *store, "asyncify_stop_unwind")?;
    let rewind = instance.get_typed_func::<i32, ()>(&mut *store, "asyncify_start_rewind")?;
    let unwind = instance.get_typed_func(&mut *store, "asyncify_start_unwind")?;
    let stop_rewind = instance.get_typed_func(&mut *store, "asyncify_stop_rewind")?;
    store.data_mut().scheduler.unwind = Some(unwind);
    store.data_mut().scheduler.stop_rewind = Some(stop_rewind);
    let start = instance.get_typed_func::<(), ()>(&mut *store, "_start")?;
    let fork = instance.get_typed_func::<(i64, i64), ()>(&mut *store, "ret_from_fork")?;
    let secondary_name = if store.data().resume_smp {
        "kw_secondary_resume"
    } else {
        "kw_secondary_entry"
    };
    let secondary = if idle.is_some() {
        Some(instance.get_typed_func::<i64, ()>(&mut *store, secondary_name)?)
    } else {
        None
    };
    let mut entry = idle.map_or(Entry::Start, Entry::Secondary);
    // Asyncify's header contains the current cursor and exclusive limit.
    let limit = u32::try_from(stack_mem.data_size(&*store))?;
    stack_mem.write(&mut *store, 0, &8u32.to_le_bytes())?;
    stack_mem.write(&mut *store, 4, &limit.to_le_bytes())?;
    if let Some(path) = store.data_mut().checkpoint.restore.take() {
        entry = if store.data().smp.is_some() {
            crate::checkpoint_smp::restore(store.data_mut(), &path)?;
            Entry::Resume
        } else {
            crate::checkpoint::restore(store, instance, stack_mem, &path)?
        };
        if store.data().checkpoint.consume_restore {
            // Later boots use the child's writable disk. Keep the checkpoint
            // for retry until the entire restore has succeeded.
            std::fs::remove_file(path)?;
        }
    }
    loop {
        if store.data().smp.is_none()
            && let Some(branch) = store.data_mut().branch_requested.take()
        {
            let result =
                crate::checkpoint::save(store, instance, stack_mem, entry, &branch.destination);
            let _ = branch.reply.send(result);
        }
        if store.data().smp.is_none()
            && std::mem::take(&mut store.data_mut().save_requested)
            && let Some(path) = store.data().checkpoint.save.clone()
        {
            match crate::checkpoint::save(store, instance, stack_mem, entry, &path) {
                Ok(()) => store.data_mut().checkpoint.save = None,
                Err(error) => {
                    eprintln!("Could not save checkpoint to {}: {error:#}", path.display())
                }
            }
        }
        if let Some(cpu) = store.data_mut().restore_cpu.take() {
            entry = cpu.restore(store, instance, stack_mem)?;
        }
        if store.data().scheduler.resuming.is_some() || store.data().poll_rewind {
            rewind.call(&mut *store, 0)?;
        }
        match entry {
            Entry::Resume => instance
                .get_typed_func::<(), ()>(&mut *store, "kw_resume")?
                .call(&mut *store, ())?,
            Entry::Start => start.call(&mut *store, ())?,
            Entry::Secondary(idle) => secondary
                .as_ref()
                .context("missing secondary entry")?
                .call(&mut *store, idle)?,
            Entry::Fork(a, b) => fork.call(&mut *store, (a, b))?,
        }
        if std::mem::take(&mut store.data_mut().poll_unwind) {
            stop.call(&mut *store, ())?;
            crate::freeze::point(store, instance, stack_mem, entry, idle)?;
            store.data_mut().poll_rewind = true;
            continue;
        }
        let switch = store
            .data_mut()
            .scheduler
            .pending
            .take()
            .context("kernel entry returned without switching")?;
        stop.call(&mut *store, ())?;
        let (buf, host) = stack_mem.data_and_store_mut(&mut *store);
        let parked = &mut host.scheduler.parked;
        let end = u32::from_le_bytes(buf[..4].try_into()?) as usize;
        let frames = buf.get(8..end).context("invalid Asyncify stack cursor")?;
        if !switch.dead {
            ensure!(
                parked
                    .insert(
                        switch.prev,
                        Parked {
                            entry,
                            stack: frames.to_vec()
                        }
                    )
                    .is_none(),
                "task was already parked"
            );
        }
        if switch.fresh {
            parked.remove(&switch.next);
            buf[..4].copy_from_slice(&8u32.to_le_bytes());
            entry = Entry::Fork(switch.prev, switch.next);
        } else {
            let task = parked
                .remove(&switch.next)
                .context("switch to unknown parked task")?;
            let end = 8 + task.stack.len();
            buf[8..end].copy_from_slice(&task.stack);
            buf[..4].copy_from_slice(&(end as u32).to_le_bytes());
            entry = task.entry;
            store.data_mut().scheduler.resuming = Some(switch.prev);
        }
    }
}
