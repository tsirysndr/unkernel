// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use crate::{
    Host, checkpoint, checkpoint_smp,
    ram::Ram,
    scheduler::{Entry, Parked},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{
        Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use wasmtime::{Instance, Memory, Store};

#[derive(Serialize, Deserialize)]
pub(crate) struct Cpu {
    pub id: i32,
    pub idle: Option<i64>,
    entry: Entry,
    stack: Vec<u8>,
    parked: HashMap<i64, Parked>,
    globals: Vec<(String, u64)>,
}
impl Cpu {
    fn capture(
        store: &mut Store<Host>,
        instance: Instance,
        stack: Memory,
        entry: Entry,
        idle: Option<i64>,
    ) -> Result<Self> {
        let buf = stack.data(&*store);
        let end = u32::from_le_bytes(buf[..4].try_into()?) as usize;
        let stack = buf
            .get(..end)
            .filter(|_| end >= 8)
            .context("invalid CPU unwind stack")?
            .to_vec();
        let globals = checkpoint::save_globals(store, instance)?;
        Ok(Self {
            id: store.data().cpu,
            idle,
            entry,
            stack,
            parked: store.data().scheduler.parked.clone(),
            globals,
        })
    }
    pub fn restore(
        self,
        store: &mut Store<Host>,
        instance: Instance,
        stack: Memory,
    ) -> Result<Entry> {
        ensure!(
            self.id == store.data().cpu,
            "checkpoint CPU identity mismatch"
        );
        stack.write(&mut *store, 0, &self.stack)?;
        checkpoint::restore_globals(store, instance, self.globals)?;
        store.data_mut().scheduler.parked = self.parked;
        store.data_mut().poll_rewind = true;
        Ok(self.entry)
    }
}

#[derive(Default)]
pub(crate) struct Rendezvous {
    // Odd generations freeze this group. The condition variable releases all
    // parked CPUs on success, timeout or an unsuccessful checkpoint write.
    generation: AtomicU64,
    slots: Mutex<HashMap<i32, Cpu>>,
    changed: Condvar,
}
impl Rendezvous {
    pub fn active(&self) -> bool {
        self.generation.load(Ordering::Acquire) % 2 == 1
    }
    pub fn cancel(&self) {
        let _slots = self.slots.lock().unwrap();
        if self.active() {
            self.generation.fetch_add(1, Ordering::Release);
            self.changed.notify_all();
        }
    }
    pub fn request(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

pub fn point(
    store: &mut Store<Host>,
    instance: Instance,
    stack: Memory,
    entry: Entry,
    idle: Option<i64>,
) -> Result<()> {
    let machine = store.data().smp.clone().unwrap();
    let freeze = &machine.freeze;
    let generation = freeze.generation.load(Ordering::Acquire);
    if generation % 2 == 0 {
        return Ok(());
    }
    let cpu = Cpu::capture(store, instance, stack, entry, idle)?;
    let mut slots = freeze.slots.lock().unwrap();
    if freeze.generation.load(Ordering::Acquire) != generation {
        return Ok(());
    }
    if cpu.id != 0 {
        slots.insert(cpu.id, cpu);
        freeze.changed.notify_all();
        drop(
            freeze
                .changed
                .wait_while(slots, |_| {
                    freeze.generation.load(Ordering::Acquire) == generation
                })
                .unwrap(),
        );
        return Ok(());
    }
    let (mut slots, timeout) = freeze
        .changed
        .wait_timeout_while(slots, Duration::from_secs(8), |s| {
            s.len() != store.data().started.len() && machine.result.get().is_none()
        })
        .unwrap();
    let mut cpus = vec![cpu];
    cpus.extend(slots.drain().map(|(_, v)| v));
    let h = store.data_mut();
    let ram = Ram::Shared(machine.memory.data());
    let save = |path: &std::path::Path| {
        ensure!(
            machine.result.get().is_none(),
            "a CPU exited during capture"
        );
        ensure!(!timeout.timed_out(), "timed out parking secondary CPUs");
        checkpoint_smp::save(h, &ram, path, Some(&cpus))
    };
    // Both requests can be pending at the same safe point.
    let result = h.branch_requested.as_ref().map(|b| save(&b.destination));
    let file = h
        .save_requested
        .then_some(h.checkpoint.save.as_deref())
        .flatten()
        .map(save);
    freeze.generation.store(generation + 1, Ordering::Release);
    freeze.changed.notify_all();
    drop(slots);
    h.park_requested = false;
    h.save_requested = false;
    if let Some(branch) = h.branch_requested.take() {
        let _ = branch.reply.send(result.unwrap());
    }
    if let Some(result) = file {
        match result {
            Ok(()) => h.checkpoint.save = None,
            Err(e) => eprintln!("Could not save checkpoint: {e:#}"),
        }
    }
    Ok(())
}
