// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Host, ram::Ram};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use wasmtime::{Instance, Store, Val};

pub struct Options {
    pub path: PathBuf,
    pub root: Option<PathBuf>,
    pub period: u64,
    pub hz: u32,
}

#[derive(PartialOrd, Ord, PartialEq, Eq)]
struct Site {
    cpu: u16,
    pid: u32,
    comm: String,
    pc: u64,
    block: u64,
    file: u32,
    offset: u64,
    tier: u8,
    kind: u8,
}

pub(crate) struct Profile {
    options: Options,
    base: usize,
    rings: usize,
    stride: usize,
    count: usize,
    cpus: usize,
    sites: BTreeMap<Site, u64>,
    next_drain: Instant,
    stop: Option<mpsc::Sender<()>>,
    dropped: u64,
    files: BTreeMap<u32, String>,
}

fn with_ram<T>(store: &mut Store<Host>, f: impl FnOnce(&mut Ram<'_>) -> Result<T>) -> Result<T> {
    if let Some(machine) = &store.data().smp {
        f(&mut Ram::Shared(machine.memory.data()))
    } else {
        let mem = store.data().memory.context("missing guest RAM")?;
        f(&mut Ram::Private(mem.data_mut(store)))
    }
}

impl Profile {
    pub fn start(
        store: &mut Store<Host>,
        instance: Instance,
        mut options: Options,
        cpus: u32,
    ) -> Result<Self> {
        if let Some(root) = &mut options.root {
            *root = root.canonicalize()?;
            ensure!(root.is_dir(), "profile root must be a directory");
        }
        ensure!(!options.path.exists(), "profile destination already exists");
        let global = instance
            .get_global(&mut *store, "kw_prof")
            .context("kernel does not export kw_prof")?;
        let base = match global.get(&mut *store) {
            Val::I32(n) => n as u32 as usize,
            Val::I64(n) => usize::try_from(n)?,
            _ => anyhow::bail!("invalid kw_prof address"),
        };
        let (rings, stride, count, bit) = with_ram(store, |ram| {
            ensure!(
                ram.word(base)? == 2 && ram.word(base + 24)? == 64,
                "unsupported guest profiler ABI"
            );
            ensure!(cpus <= ram.word(base + 16)?, "too many profiler CPUs");
            let rings = base + ram.word(base + 32)? as usize;
            let stride = ram.word(base + 28)? as usize;
            let count = ram.word(base + 20)? as usize;
            let bit = ram.word(base + 36)?;
            ensure!(
                bit < 32 && count > 0 && 64 + count * 64 <= stride,
                "invalid profiler layout"
            );
            ram.range(rings, stride * cpus as usize)?;
            for cpu in 0..cpus as usize {
                let start = rings + cpu * stride;
                ram.set_word(start + 32, ram.word(start)?)?;
            }
            ram.timestamp(base + 8, options.period)?;
            Ok((rings, stride, count, bit))
        })?;
        let stop = if options.hz > 0
            && let Some(machine) = &store.data().smp
        {
            let mem = machine.memory.clone();
            let first = store.data().irq.context("missing primary IRQ")?;
            let delay = Duration::from_secs_f64(1.0 / f64::from(options.hz));
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || {
                let mut ram = Ram::Shared(mem.data());
                while rx.recv_timeout(delay) == Err(mpsc::RecvTimeoutError::Timeout) {
                    for cpu in 0..cpus as usize {
                        let word = if cpu == 0 {
                            first
                        } else {
                            ram.word(base + 56 + 4 * cpu).unwrap_or(0) as usize
                        };
                        if word != 0 {
                            let _ = ram.raise(word, 1 << bit);
                        }
                    }
                }
            });
            Some(tx)
        } else {
            options.hz = 0;
            None
        };
        ensure!(
            options.period != 0 || options.hz != 0,
            "time-only profiling needs a shared-memory kernel"
        );
        with_ram(store, |ram| {
            ram.set_word(
                base + 4,
                u32::from(options.period != 0) * 2 + u32::from(options.hz != 0),
            )
        })?;
        Ok(Self {
            options,
            base,
            rings,
            stride,
            count,
            cpus: cpus as usize,
            stop,
            sites: Default::default(),
            files: Default::default(),
            next_drain: Instant::now(),
            dropped: 0,
        })
    }

    pub fn drain(&mut self, ram: &mut Ram<'_>, force: bool) -> Result<()> {
        if !force && Instant::now() < self.next_drain {
            return Ok(());
        }
        self.next_drain = Instant::now() + Duration::from_millis(20);
        let mut dropped = 0;
        for cpu in 0..self.cpus {
            let r = self.rings + cpu * self.stride;
            let head = ram.word(r)?;
            let mut tail = ram.word(r + 32)?;
            ensure!(
                head.wrapping_sub(tail) as usize <= self.count,
                "invalid profile ring cursor"
            );
            dropped += u64::from(ram.word(r + 4)?);
            while tail != head {
                let p = r + 64 + (tail as usize % self.count) * 64;
                let get32 = |at| ram.word(p + at);
                let get64 =
                    |off: usize| -> Result<u64> { Ok(u64::from_le_bytes(ram.read(p + off)?)) };
                let comm = ram.read::<16>(p + 40)?;
                let pid = get32(28)?;
                let site = Site {
                    cpu: u16::from_le_bytes(ram.read(p + 32)?),
                    pid: if pid == 0 { get32(24)? } else { pid },
                    comm: cstr(&comm),
                    pc: get64(0)?,
                    block: get64(8)?,
                    kind: ram.read::<1>(p + 34)?[0],
                    tier: ram.read::<1>(p + 35)?[0],
                    file: get32(36)?,
                    offset: get64(56)?,
                };
                *self.sites.entry(site).or_default() += 1;
                tail = tail.wrapping_add(1);
            }
            ram.set_word(r + 32, head)?;
        }
        self.dropped = dropped;
        let files = ram.word(self.base + 40)? as usize;
        let size = ram.word(self.base + 48)? as usize;
        let len = ram.word(self.base + 52)?.min(ram.word(self.base + 44)?);
        if files != 0 && (1..=4096).contains(&size) {
            for id in self.files.len() as u32 + 1..=len {
                let bytes = ram.bytes(files + (id as usize - 1) * size, size)?;
                self.files.insert(id, cstr(&bytes));
            }
        }
        Ok(())
    }

    pub fn finish(mut self, store: &mut Store<Host>) -> Result<()> {
        self.stop.take();
        with_ram(store, |ram| {
            ram.set_word(self.base + 4, 0)?;
            self.drain(ram, true)
        })?;
        let symbols: BTreeMap<_, _> = if let Some(root) = &self.options.root {
            self.files
                .iter()
                .filter_map(|(&id, path)| Some((id, load_symbols(root, path)?)))
                .collect()
        } else {
            BTreeMap::new()
        };
        let rows = self
            .sites
            .iter()
            .map(|(s, n)| {
                let mut row = json!({
                    "cpu":s.cpu,"pid":s.pid,"comm":s.comm,"pc":format!("{:#x}",s.pc),
                    "prevBlockPc":format!("{:#x}",s.block),"offset":format!("{:#x}",s.offset),
                    "path":self.files.get(&s.file),"tier":s.tier,"kind":s.kind,"samples":n
                });
                if let Some((start, (name, size))) = symbols
                    .get(&s.file)
                    .and_then(|table| table.range(..=s.offset).next_back())
                    && (*size == 0 || s.offset - start < *size)
                {
                    row["symbol"] = json!(format!("{name}+0x{:x}", s.offset - start));
                }
                row
            })
            .collect::<Vec<_>>();
        let parent = self
            .options
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(
            &mut tmp,
            &json!({"hz":self.options.hz,"insns":self.options.period,"dropped":self.dropped,"rows":rows}),
        )?;
        tmp.persist_noclobber(&self.options.path)?;
        Ok(())
    }
}

fn cstr(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes.split(|&b| b == 0).next().unwrap_or_default()).into_owned()
}

fn load_symbols(root: &Path, path: &str) -> Option<BTreeMap<u64, (String, u64)>> {
    use object::{Object, ObjectSection, ObjectSymbol};
    let relative = Path::new(path).strip_prefix("/").ok()?;
    let file = root.join(relative).canonicalize().ok()?;
    if !file.starts_with(root) || !file.is_file() {
        return None;
    }
    let bytes = std::fs::read(file).ok()?;
    let elf = object::File::parse(&*bytes).ok()?;
    let mut symbols = BTreeMap::new();
    for sym in elf.symbols().chain(elf.dynamic_symbols()) {
        if !sym.is_definition() || sym.kind() != object::SymbolKind::Text {
            continue;
        }
        let Some(section) = sym
            .section_index()
            .and_then(|i| elf.section_by_index(i).ok())
        else {
            continue;
        };
        let (Some((base, len)), Ok(name)) = (section.file_range(), sym.name()) else {
            continue;
        };
        let Some(off) = sym
            .address()
            .checked_sub(section.address())
            .filter(|&off| off < len)
        else {
            continue;
        };
        symbols
            .entry(base + off)
            .or_insert_with(|| (name.to_owned(), sym.size()));
    }
    Some(symbols)
}
