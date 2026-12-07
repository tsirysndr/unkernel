// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{
    Host,
    scheduler::{Entry, Parked},
};
use anyhow::{Context, Result, ensure};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use wasmtime::{Global, Instance, Memory, Store, Val};

#[derive(Default)]
pub struct Options {
    pub inherit_network: bool,
    pub consume_restore: bool,
    pub save: Option<PathBuf>,
    pub restore: Option<PathBuf>,
    pub branch_socket: Option<PathBuf>,
}

impl Options {
    pub(crate) fn enabled(&self) -> bool {
        self.save.is_some() || self.restore.is_some() || self.branch_socket.is_some()
    }
}

#[derive(Serialize, Deserialize)]
struct State {
    kernel: [u8; 32],
    initrd: [u8; 32],
    cmdline: Vec<String>,
    ram: u64,
    stacks: u64,
    disks: u32,
    elapsed: u64,
    input: VecDeque<u8>,
    size: u32,
    init_pos: Option<usize>,
    entry: Entry,
    resuming: Option<i64>,
    parked: HashMap<i64, Parked>,
    globals: Vec<(String, u64)>,
}

fn globals(store: &mut Store<Host>, instance: Instance) -> Vec<(String, Global)> {
    instance
        .exports(&mut *store)
        .filter_map(|e| {
            let name = e.name().to_owned();
            if name.starts_with("kw_checkpoint_global_") {
                Some((name, e.into_global()?))
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn save_globals(
    store: &mut Store<Host>,
    instance: Instance,
) -> Result<Vec<(String, u64)>> {
    let mut saved = Vec::new();
    for (name, g) in globals(store, instance) {
        let bits = match g.get(&mut *store) {
            Val::I32(v) => u64::from(v as u32),
            Val::I64(v) => v as u64,
            Val::F32(v) => u64::from(v),
            Val::F64(v) => v,
            _ => anyhow::bail!("unsupported global {name}"),
        };
        saved.push((name, bits));
    }
    Ok(saved)
}

pub(crate) fn save(
    store: &mut Store<Host>,
    instance: Instance,
    stack: Memory,
    entry: Entry,
    path: &Path,
) -> Result<()> {
    let ram = store
        .data()
        .memory
        .context("checkpoint requires private guest RAM")?;
    let saved = save_globals(store, instance)?;
    // Parked task stacks are restored to the live scheduler before returning,
    // including when encoding or writing the checkpoint fails.
    let h = store.data_mut();
    let state = State {
        kernel: h.checkpoint_kernel,
        initrd: Sha256::digest(&h.initrd).into(),
        cmdline: h.args.clone(),
        ram: ram.data_size(&*store) as u64,
        stacks: stack.data_size(&*store) as u64,
        disks: store.data().disks.len() as u32,
        elapsed: store.data().boot.elapsed().as_nanos() as u64,
        input: store.data().input.clone(),
        size: store.data().console_size,
        init_pos: store.data().init_pos,
        entry,
        resuming: store.data().scheduler.resuming,
        globals: saved,
        parked: std::mem::take(&mut store.data_mut().scheduler.parked),
    };
    let meta = postcard::to_allocvec(&state);
    store.data_mut().scheduler.parked = state.parked;
    let meta = meta?;
    publish(path, b"KWNATIVE\x01", &meta, |out| {
        out.write_all(ram.data(&*store))?;
        out.write_all(stack.data(&*store))?;
        for disk in &store.data().disks {
            disk.save_overlay(out, path)?;
        }
        save_transport(store.data(), out)
    })
}

pub(crate) fn publish(
    path: &Path,
    magic: &[u8; 9],
    meta: &[u8],
    write: impl FnOnce(&mut GzEncoder<&mut File>) -> Result<()>,
) -> Result<()> {
    ensure!(
        meta.len() <= 128 << 20,
        "checkpoint task metadata too large"
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let mut out = GzEncoder::new(file.as_file_mut(), Compression::fast());
    out.write_all(magic)?;
    out.write_all(&(meta.len() as u32).to_le_bytes())?;
    out.write_all(meta)?;
    write(&mut out)?;
    out.finish()?.sync_all()?;
    file.persist_noclobber(path)?;
    eprintln!("Saved guest checkpoint to {}", path.display());
    Ok(())
}

pub(crate) fn restore(
    store: &mut Store<Host>,
    instance: Instance,
    stack: Memory,
    path: &Path,
) -> Result<Entry> {
    let ram = store
        .data()
        .memory
        .context("restore requires private guest RAM")?;
    let mut input = GzDecoder::new(File::open(path)?);
    let state: State = read_state(&mut input, b"KWNATIVE\x01")?;
    let h = store.data();
    ensure!(
        state.kernel == h.checkpoint_kernel
            && state.cmdline == h.args
            && state.initrd == <[u8; 32]>::from(Sha256::digest(&h.initrd)),
        "checkpoint kernel, command line or initrd mismatch"
    );
    ensure!(
        state.ram == ram.data_size(&*store) as u64
            && state.stacks == stack.data_size(&*store) as u64
            && state.disks as usize == h.disks.len(),
        "checkpoint RAM size or disk count mismatch"
    );
    ensure!(
        state.init_pos.is_none_or(|offset| offset <= h.initrd.len()),
        "invalid checkpoint initrd position"
    );
    let stack_capacity = stack.data_size(&*store).saturating_sub(8);
    ensure!(
        state
            .parked
            .values()
            .all(|task| task.stack.len() <= stack_capacity),
        "invalid checkpoint parked stack size"
    );
    input.read_exact(ram.data_mut(&mut *store))?;
    input.read_exact(stack.data_mut(&mut *store))?;
    for d in &mut store.data_mut().disks {
        d.restore_overlay(&mut input)?;
    }
    restore_transport(store.data_mut(), &mut input)?;
    restore_globals(store, instance, state.globals)?;
    let h = store.data_mut();
    h.input = state.input;
    h.console_size = state.size;
    h.resized = true;
    h.init_pos = state.init_pos;
    h.boot = Instant::now()
        .checked_sub(Duration::from_nanos(state.elapsed))
        .context("invalid saved guest uptime")?;
    h.scheduler.parked = state.parked;
    h.scheduler.resuming = state.resuming;
    Ok(state.entry)
}

pub(crate) fn read_state<T: serde::de::DeserializeOwned>(
    input: &mut impl Read,
    expected: &[u8; 9],
) -> Result<T> {
    let mut magic = [0; 9];
    input.read_exact(&mut magic)?;
    ensure!(&magic == expected, "unknown native checkpoint format");
    let mut len = [0; 4];
    input.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    ensure!(len <= 128 << 20, "invalid checkpoint metadata length");
    let mut meta = vec![0; len];
    input.read_exact(&mut meta)?;
    Ok(postcard::from_bytes(&meta)?)
}

pub(crate) fn save_transport(h: &Host, out: &mut impl Write) -> Result<()> {
    if let Some(network) = &h.branch_network {
        network.save(out)?;
    }
    if let Some(device) = &h.vsock {
        device.save_console_transport(out)?;
    }
    Ok(())
}

pub(crate) fn restore_transport(h: &mut Host, input: &mut impl Read) -> Result<()> {
    fn tag(input: &mut impl Read) -> Result<Option<[u8; 4]>> {
        let mut tag = [0; 4];
        if input.read(&mut tag[..1])? == 0 {
            return Ok(None);
        }
        input.read_exact(&mut tag[1..])?;
        Ok(Some(tag))
    }
    let mut next = tag(input)?;
    // Older offline snapshots have no Ethernet transport. Keep their saved
    // device topology when the caller did not request a network mode.
    if h.checkpoint.inherit_network && next != Some(*b"KNT1") {
        h.branch_network = None;
        h.net = None;
    }
    ensure!(
        (next == Some(*b"KNT1")) == h.branch_network.is_some(),
        "checkpoint network mismatch: restore with the same --net=user or --net=none mode"
    );
    if let Some(network) = &mut h.branch_network {
        network.restore(input, &mut h.frames)?;
        h.net_irq_pending = !h.frames.is_empty();
        next = tag(input)?;
    }
    let Some(next) = next else {
        h.vsock = None;
        return Ok(());
    };
    ensure!(&next == b"KTTY", "unknown checkpoint transport");
    if h.vsock.is_none() {
        h.vsock = Some(unkernel_vsock::Device::new(
            vec![],
            &[],
            &[],
            unkernel_vsock::MountMode::Kwtty,
        )?);
    }
    h.vsock.as_mut().unwrap().restore_console_transport(input)?;
    ensure!(
        input.read(&mut [0])? == 0,
        "unexpected checkpoint trailing data"
    );
    Ok(())
}

pub(crate) fn restore_globals(
    store: &mut Store<Host>,
    instance: Instance,
    values: Vec<(String, u64)>,
) -> Result<()> {
    let globs = globals(store, instance);
    ensure!(
        globs.len() == values.len(),
        "checkpoint global count mismatch"
    );
    for ((name, g), (key, bits)) in globs.into_iter().zip(values) {
        ensure!(name == key, "checkpoint globals mismatch");
        let value = match g.get(&mut *store) {
            Val::I32(_) => Val::I32(bits as i32),
            Val::I64(_) => Val::I64(bits as i64),
            Val::F32(_) => Val::F32(bits as u32),
            Val::F64(_) => Val::F64(bits),
            _ => anyhow::bail!("unsupported checkpoint global {name}"),
        };
        g.set(&mut *store, value)?;
    }
    Ok(())
}
