// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod branch;
pub mod checkpoint;
mod checkpoint_smp;
mod devices;
mod freeze;
use unkernel_net::ethernet;
mod jit;
use unkernel_kernel as prepare;
pub mod profile;
mod ram;
mod smp;
pub mod stats;
use ram::Ram;
mod scheduler;
use unkernel_console as session;
mod wasi;

use anyhow::{Context, Result, bail, ensure};
use devices::{block_submit, put};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    io::{self, IsTerminal, Read},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::mpsc};
use unkernel_disk::Disk;
use wasmtime::{
    Caller, Config, Engine, ExternType, Linker, Memory, MemoryType, Module, Store, Val,
};

pub use unkernel_vsock::{Device as Vsock, Mount, MountMode};

pub use unkernel_media::{Audio, Camera};

pub struct GuestConfig {
    pub checkpoint: checkpoint::Options,
    pub audio: Audio,
    pub profile: Option<profile::Options>,
    pub camera: bool,
    pub serial: bool,
    pub display: Option<u32>,
    pub vsock: Option<unkernel_vsock::Device>,
    pub cpus: u32,
    pub mem: u32,
    pub append: Option<String>,
    pub initrd: Option<PathBuf>,
    pub skip_embedded_initrd: bool,
    pub disk: Vec<String>,
    pub jit: bool,
    pub stats: Option<stats::JitStats>,
    pub snapshot: bool,
    pub data: Option<PathBuf>,
    pub data_template: Option<PathBuf>,
    pub size: Option<u32>,
    pub input: Option<String>,
    pub input_delay: Duration,
}

enum Event {
    Branch(branch::Capture),
    Input(Vec<u8>),
    Script(session::script::Action),
    Frame(Vec<u8>),
    Resize(u32),
    Quit,
    NetError(String),
}

// Send the event before setting the readiness bit. A racing CPU either sees
// the queued event or finds the IRQ word nonzero when it enters atomic_wait.
#[derive(Clone, Default)]
struct Wake(Arc<OnceLock<(wasmtime::SharedMemory, usize)>>);
impl Wake {
    fn notify(&self, bits: u32) -> Result<()> {
        if let Some((mem, addr)) = self.0.get() {
            Ram::Shared(mem.data()).raise(*addr, bits)?;
            mem.atomic_notify(*addr as u64, u32::MAX)?;
        }
        Ok(())
    }
}
#[derive(Clone)]
struct InputSender {
    tx: mpsc::Sender<Event>,
    wake: Wake,
}
impl InputSender {
    fn send(&self, event: Event) -> Result<()> {
        let bits = if matches!(event, Event::Frame(_) | Event::NetError(_)) {
            4
        } else {
            2
        };
        self.tx
            .blocking_send(event)
            .map_err(|_| anyhow::anyhow!("kernel has exited"))?;
        self.wake.notify(bits)
    }
}

pub struct Host {
    checkpoint: checkpoint::Options,
    checkpoint_kernel: [u8; 32],
    save_requested: bool,
    park_requested: bool,
    resume_smp: bool,
    poll_unwind: bool,
    poll_rewind: bool,
    restore_cpu: Option<freeze::Cpu>,
    branch_requested: Option<branch::Capture>,
    profile: Option<profile::Profile>,
    input_mask: u32,
    evdev: VecDeque<[i32; 4]>,
    captures: VecDeque<PathBuf>,
    framebuffer: Option<devices::Framebuffer>,
    audio: Audio,
    camera: Option<Camera>,
    serial: Option<devices::Serial>,
    display: Option<u32>,
    jit: jit::Jit,
    scheduler: scheduler::Scheduler,
    smp: Option<Arc<smp::Machine>>,
    cpu: i32,
    console_size: u32,
    resized: bool,
    init_flag: Option<usize>,
    started: HashSet<i32>,
    args: Vec<String>,
    boot: Instant,
    input: VecDeque<u8>,
    rx: mpsc::Receiver<Event>,
    net: Option<UnixStream>,
    branch_network: Option<unkernel_net::BranchNetwork>,
    net_offload: bool,
    vsock: Option<unkernel_vsock::Device>,
    frames: VecDeque<Vec<u8>>,
    net_irq_pending: bool,
    eof: bool,
    irq: Option<usize>,
    memory: Option<Memory>,
    disks: Vec<Disk>,
    initrd: Vec<u8>,
    init_pos: Option<usize>,
    exit: Option<u8>,
}

impl Host {
    fn empty(boot: Instant) -> Self {
        Self {
            jit: Default::default(),
            scheduler: Default::default(),
            checkpoint: Default::default(),
            checkpoint_kernel: [0; 32],
            save_requested: false,
            park_requested: false,
            resume_smp: false,
            poll_unwind: false,
            poll_rewind: false,
            restore_cpu: None,
            branch_requested: None,
            profile: None,
            input_mask: 0,
            evdev: Default::default(),
            captures: Default::default(),
            framebuffer: None,
            audio: Audio::default(),
            camera: None,
            serial: None,
            display: None,
            smp: None,
            cpu: 0,
            console_size: 0,
            resized: false,
            init_flag: None,
            started: Default::default(),
            args: Vec::new(),
            boot,
            input: Default::default(),
            rx: mpsc::channel(1).1,
            eof: false,
            net: None,
            branch_network: None,
            net_offload: false,
            vsock: None,
            frames: Default::default(),
            net_irq_pending: false,
            irq: None,
            memory: None,
            disks: Vec::new(),
            initrd: Vec::new(),
            init_pos: None,
            exit: None,
        }
    }
    fn event(&mut self, event: Event) -> Result<()> {
        match event {
            Event::Branch(capture) => self.branch_requested = Some(capture),
            Event::Input(data) => self.input.extend(data),
            Event::Script(session::script::Action::Save) => self.save_requested = true,
            Event::Script(session::script::Action::Events(events)) => {
                if self.evdev.len() + events.len() <= 4096 {
                    self.evdev.extend(
                        events
                            .into_iter()
                            .filter(|e| self.input_mask & (1 << e[0]) != 0),
                    );
                }
            }
            Event::Script(session::script::Action::Frame(path)) => self.captures.push_back(path),
            Event::Script(session::script::Action::Text(bytes)) => self.input.extend(bytes),
            Event::Script(session::script::Action::Delay(_)) => {}
            Event::Frame(data) => {
                if self.frames.len() < 128 {
                    self.net_irq_pending = true;
                    self.frames.push_back(data)
                }
            }
            Event::Resize(size) => {
                self.console_size = size;
                self.resized = true;
            }
            Event::Quit => {
                self.exit = Some(0);
                bail!("console closed")
            }
            Event::NetError(error) => bail!("network socket: {error}"),
        }
        Ok(())
    }
    fn pump(&mut self, b: &mut Ram<'_>) -> Result<()> {
        if let Some(profile) = &mut self.profile {
            profile.drain(b, false)?;
        }
        if self.smp.as_ref().is_some_and(|m| m.result.get().is_some()) {
            bail!("another CPU stopped")
        }
        while let Ok(event) = self.rx.try_recv() {
            self.event(event)?
        }
        if self.smp.is_some()
            && !self.park_requested
            && (self.branch_requested.is_some()
                || (self.save_requested && self.checkpoint.save.is_some()))
        {
            if self.smp.as_ref().unwrap().generic {
                self.smp.as_ref().unwrap().freeze.request();
            } else {
                b.raise(self.irq.context("missing snapshot IRQ word")?, 1 << 8)?;
            }
            self.park_requested = true;
        }
        while let Some(path) = self.captures.pop_front() {
            if let Some(fb) = &self.framebuffer {
                fb.capture(b, &path)?;
            } else {
                eprintln!("No open guest framebuffer for {}", path.display());
            }
        }
        if let Some(device) = &mut self.vsock {
            device.poll()?;
        }
        let vsock_ready = self.vsock.as_mut().is_some_and(|v| v.take_irq());
        let bits = (u32::from(!self.evdev.is_empty()) << 5)
            | (u32::from(vsock_ready) << 6)
            | (u32::from(self.resized || !self.input.is_empty()) << 1)
            | (u32::from(self.net_irq_pending) << 2);
        if bits != 0
            && let Some(p) = self.irq
        {
            b.raise(p, bits)?;
            // NAPI drains the queue after the guest returns from its IRQ handler.
            self.net_irq_pending = false;
            self.resized = false;
        }
        Ok(())
    }

    fn wait(&mut self, timeout: Option<Duration>) -> Result<()> {
        let timeout = match self.vsock.as_ref().and_then(|v| v.poll_interval()) {
            Some(d) => Some(timeout.map_or(d, |t| t.min(d))),
            None => timeout,
        };
        if let Some(machine) = &self.smp {
            // Guest IPIs and host events notify this same Wasmtime wait queue.
            let addr = self.irq.context("missing primary IRQ word")?;
            machine.memory.atomic_wait32(addr as u64, 0, timeout)?;
            return Ok(());
        }
        Handle::current().block_on(async {
            if self.eof {
                if let Some(d) = timeout {
                    tokio::time::sleep(d).await
                } else {
                    std::future::pending::<()>().await
                }
                return Ok(());
            }
            let input = if let Some(delay) = timeout {
                match tokio::time::timeout(delay, self.rx.recv()).await {
                    Ok(input) => input,
                    Err(_) => return Ok(()),
                }
            } else {
                self.rx.recv().await
            };
            if let Some(event) = input {
                self.event(event)?
            } else {
                self.eof = true
            }
            Ok(())
        })
    }
}

fn import(
    module: &str,
    name: &str,
    mut c: Caller<Host>,
    params: &[Val],
    results: &mut [Val],
) -> Result<()> {
    let shared = c.data().smp.as_ref().map(|s| s.memory.clone());
    if let Some(shared) = shared {
        return dispatch(
            module,
            name,
            c.data_mut(),
            &mut Ram::Shared(shared.data()),
            params,
            results,
        );
    }
    let mem = c.data().memory.context("missing RAM")?;
    let (b, h) = mem.data_and_store_mut(&mut c);
    dispatch(module, name, h, &mut Ram::Private(b), params, results)
}
fn dispatch(
    module: &str,
    name: &str,
    h: &mut Host,
    b: &mut Ram<'_>,
    params: &[Val],
    results: &mut [Val],
) -> Result<()> {
    if h.cpu != 0 {
        ensure!(
            matches!(
                name,
                "clock_time_get"
                    | "random_get"
                    | "fd_write"
                    | "sched_yield"
                    | "proc_exit"
                    | "wasm_init_flag"
                    | "wasm_cpu_count"
                    | "wasm_cpu_start"
                    | "wasm_stack_drop"
                    | "wasm_dump_stacktrace"
            ),
            "CPU {} called primary-only {name}",
            h.cpu
        );
    }
    let result = if module == "wasi_snapshot_preview1" {
        wasi::call(name, h, b, params)? as i64
    } else if module == "unkernel" {
        match name {
            "wasm_init_flag" => h.init_flag.unwrap_or(0) as i64,
            "wasm_cpu_count" => h.smp.as_ref().map_or(1, |s| s.count) as i64,
            "wasm_cpu_start" => {
                smp::start(h, params[0].unwrap_i32(), params[1].unwrap_i64())? as i64
            }
            "wasm_snapshot_point" => checkpoint_smp::point(
                h,
                b,
                params[0].unwrap_i32(),
                usize::try_from(params[1].unwrap_i64())?,
            ),
            "wasm_stack_drop" => {
                h.scheduler.drop_stack(params[0].unwrap_i64());
                0
            }
            "wasm_driver_block_info" => {
                if let Some(d) = h.disks.get(params[0].unwrap_i32() as u32 as usize) {
                    let addr = params[1].unwrap_i64() as usize;
                    put(b, addr, &d.size().to_le_bytes())?;
                    put(
                        b,
                        addr + 8,
                        &(if d.readonly() { 1u32 } else { 2 }).to_le_bytes(),
                    )?;
                    put(b, addr + 12, &512u32.to_le_bytes())?;
                    0
                } else {
                    -19
                }
            }
            "wasm_driver_block_submit" => {
                block_submit(b, &mut h.disks, params[0].unwrap_i64() as usize)? as i64
            }
            "wasm_driver_net_init" => {
                if h.net.is_none() {
                    -1
                } else {
                    put(
                        b,
                        params[0].unwrap_i64() as usize,
                        &[0x5a, 0x94, 0xef, 0xe4, 0x0c, 0xee],
                    )?;
                    0
                }
            }
            "wasm_driver_net_send" => {
                let addr = usize::try_from(params[0].unwrap_i64())?;
                let n = usize::try_from(params[1].unwrap_i64())?;
                ensure!(n <= 65535 + 14, "invalid frame length");
                let data = b.bytes(addr, n)?;
                let net = h.net.as_mut().context("network not attached")?;
                if let Some(network) = &mut h.branch_network {
                    network.observe(&data, true);
                }
                ethernet::send(net, data, h.net_offload)?;
                n as i64
            }
            "wasm_driver_net_rx_len" => h.frames.front().map_or(0, |f| f.len() as i64),
            "wasm_driver_net_recv" => {
                if let Some(frame) = h.frames.pop_front() {
                    let n = frame.len().min(usize::try_from(params[1].unwrap_i64())?);
                    let addr = params[0].unwrap_i64() as usize;
                    if addr != 0 {
                        put(b, addr, &frame[..n])?;
                        if n == frame.len()
                            && let Some(network) = &mut h.branch_network
                        {
                            network.observe(&frame, false);
                        }
                    }
                    frame.len() as i64
                } else {
                    0
                }
            }
            "wasm_driver_vsock_init" => h.vsock.as_mut().map_or(-19, |v| {
                v.init(params[0].unwrap_i32() as u32, params[1].unwrap_i32() as u32)
            }) as i64,
            "wasm_driver_9p_mount" => {
                let index = params[0].unwrap_i32() as u32 as usize;
                if let Some((path, ro)) = h.vsock.as_ref().and_then(|v| v.mount(index)) {
                    let cap = params[2].unwrap_i32() as u32 as usize;
                    if path.len() >= cap {
                        -36
                    } else {
                        let addr = usize::try_from(params[1].unwrap_i64())?;
                        put(b, addr, path.as_bytes())?;
                        put(b, addr + path.len(), &[0])?;
                        i64::from(ro)
                    }
                } else {
                    -2
                }
            }
            "wasm_driver_9p_status" => {
                if let Some(v) = h.vsock.as_mut() {
                    v.mount_status(params[0].unwrap_i32())?;
                }
                0
            }
            "wasm_driver_vsock_keep" => 0,
            "wasm_driver_vsock_rx_len" => h.vsock.as_mut().map_or(0, |v| v.rx_len()) as i64,
            "wasm_driver_vsock_recv" => {
                if let Some(p) = h.vsock.as_mut().and_then(|v| v.recv()) {
                    let addr = params[0].unwrap_i64() as usize;
                    if addr != 0 {
                        put(
                            b,
                            addr,
                            &p[..p.len().min(params[1].unwrap_i32() as u32 as usize)],
                        )?;
                    }
                    p.len() as i64
                } else {
                    0
                }
            }
            "wasm_driver_vsock_send" => {
                let n = params[2].unwrap_i32() as u32 as usize;
                ensure!(n <= 65536, "invalid vsock payload");
                let hdr = b.read(params[0].unwrap_i64() as usize)?;
                let data = b.bytes(params[1].unwrap_i64() as usize, n)?;
                let device = h.vsock.as_mut().context("vsock disabled")?;
                let result = device.send(&hdr, &data)?;
                if device.take_irq()
                    && let Some(addr) = h.irq
                {
                    b.raise(addr, 1 << 6)?;
                }
                result as i64
            }
            "wasm_driver_virtio_init" | "wasm_driver_block_reap" => 0,
            "wasm_driver_fb_init" => {
                if h.display.is_some() {
                    0
                } else {
                    -19
                }
            }
            "wasm_driver_fb_mode" => h.display.unwrap_or(0).into(),
            // No monitor-specific physical dimensions are available on the headless host.
            "wasm_driver_fb_attach" => {
                h.framebuffer = devices::Framebuffer::attach(b, params)?;
                0
            }
            "wasm_driver_input_init" => {
                if h.display.is_some() {
                    0
                } else {
                    -19
                }
            }
            "wasm_driver_input_state" => {
                h.input_mask = params[0].unwrap_i32() as u32;
                0
            }
            "wasm_driver_input_read" => {
                let addr = usize::try_from(params[0].unwrap_i64())?;
                let n = h.evdev.len().min(usize::try_from(params[1].unwrap_i64())?);
                b.range(addr, n * 12)?;
                for (i, [dev, kind, code, value]) in h.evdev.drain(..n).enumerate() {
                    let at = addr + i * 12;
                    for (off, v) in [(0, dev), (2, kind), (4, code), (6, 0)] {
                        b.put(at + off, &(v as u16).to_le_bytes())?;
                    }
                    b.put(at + 8, &value.to_le_bytes())?;
                }
                n as i64
            }
            n if n.starts_with("wasm_driver_serial_") => {
                if let Some(serial) = &mut h.serial {
                    let result = serial.call(n, b, params)?;
                    if serial.needs_irq()
                        && let Some(addr) = h.irq
                    {
                        b.raise(addr, 1 << 12)?;
                    }
                    result
                } else {
                    -19
                }
            }
            "wasm_driver_camera_init" => {
                if h.camera.is_some() {
                    0
                } else {
                    -19
                }
            }
            "wasm_driver_camera_stream" => {
                if let Some(camera) = &mut h.camera {
                    camera.stream(
                        params[0].unwrap_i32() as u32,
                        params[1].unwrap_i32() as u32,
                        params[2].unwrap_i32() as u32,
                    );
                }
                0
            }
            "wasm_driver_camera_frame" => {
                let addr = usize::try_from(params[0].unwrap_i64())?;
                let n = usize::try_from(params[1].unwrap_i64())?;
                b.range(addr, n)?;
                if let Some(frame) = h.camera.as_mut().and_then(|cam| cam.frame(n)) {
                    b.put(addr, &frame)?;
                    n as i64
                } else {
                    0
                }
            }
            "wasm_driver_sound_init" => h.audio.init(),
            "wasm_driver_sound_event" | "wasm_driver_sound_capture_event" => {
                h.audio.event(
                    name == "wasm_driver_sound_capture_event",
                    params[0].unwrap_i32(),
                    params[1].unwrap_i32(),
                    params[2].unwrap_i32(),
                    params[3].unwrap_i32(),
                );
                0
            }
            "wasm_driver_sound_write" | "wasm_driver_sound_read" => {
                let addr = usize::try_from(params[0].unwrap_i64())?;
                let n = usize::try_from(params[1].unwrap_i64())?;
                b.range(addr, n)?;
                if name == "wasm_driver_sound_write" {
                    h.audio.write(&b.bytes(addr, n)?)?;
                    0
                } else {
                    let mut buffer = vec![0; n.min(65536)];
                    let used = h.audio.read(&mut buffer)?;
                    b.put(addr, &buffer[..used])?;
                    used as i64
                }
            }
            "wasm_driver_console_size" => h.console_size.into(),
            "wasm_dump_stacktrace" => {
                if params[1].unwrap_i64() > 0 {
                    put(b, params[0].unwrap_i64() as usize, &[0])?
                }
                0
            }
            n if n.starts_with("wasm_driver_") && n.ends_with("_init") => -19,
            _ => bail!("unavailable kernel import {module}.{name} was called"),
        }
    } else {
        bail!("unknown import namespace {module}")
    };
    if let Some(slot) = results.first_mut() {
        *slot = match slot {
            Val::I64(_) => Val::I64(result),
            Val::I32(_) => Val::I32(result as i32),
            _ => bail!("unexpected return type for {name}"),
        };
    }
    Ok(())
}

pub struct CompiledKernel {
    module: Module,
    bytes: Vec<u8>,
}

impl CompiledKernel {
    pub fn is_linux(&self) -> bool {
        self.module.get_export("linux_banner").is_some()
    }

    pub fn imports(&self, name: &str) -> bool {
        self.module
            .imports()
            .any(|i| i.module() == "unkernel" && i.name() == name)
    }
}

pub fn load_kernel(path: PathBuf) -> Result<CompiledKernel> {
    load_for_session(path, false)
}
pub fn load_for_session(path: PathBuf, checkpoint: bool) -> Result<CompiledKernel> {
    let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    let mut shared = false;
    let mut generic = false;
    if checkpoint {
        for item in wasmparser::Parser::new(0).parse_all(&bytes) {
            match item? {
                wasmparser::Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        if let wasmparser::TypeRef::Memory(m) = import?.ty {
                            shared |= m.shared;
                        }
                    }
                }
                wasmparser::Payload::ExportSection(section) => {
                    for export in section {
                        generic |= export?.name == prepare::CHECKPOINT_COUNTER;
                    }
                    break;
                }
                _ => {}
            }
        }
    }
    let bytes = if checkpoint && !shared {
        prepare::checkpoint_module(&bytes)?
    } else if checkpoint && generic {
        prepare::smp_checkpoint_module(&bytes)?
    } else {
        bytes
    };
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .wasm_exceptions(true)
        .wasm_multi_memory(true);
    config
        .wasm_threads(true)
        .shared_memory(true)
        .epoch_interruption(true);
    // Wasmtime publishes a cache entry after compilation. Coordinate workers
    // sharing this cache so simultaneous cold boots only compile once.
    let mut compile_lock = None;
    match wasmtime::Cache::new(wasmtime::CacheConfig::new()) {
        Ok(cache) => {
            let key = format!("unkernel-{:x}.lock", Sha256::digest(&bytes));
            match fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(cache.directory().join(key))
                .and_then(|file| {
                    file.lock()?;
                    Ok(file)
                }) {
                Ok(file) => compile_lock = Some(file),
                Err(e) => eprintln!("Native code cache lock unavailable: {e}"),
            }
            config.cache(Some(cache));
        }
        Err(e) => eprintln!("Native code cache unavailable: {e}"),
    }
    let engine = Engine::new(&config)?;
    let module = Module::from_binary(&engine, &bytes)?;
    drop(compile_lock);
    ensure!(
        module.get_export(prepare::STACK_MEMORY).is_some(),
        "run 'unkernel prepare' on the kernel first"
    );
    Ok(CompiledKernel { module, bytes })
}

pub fn boot(
    options: GuestConfig,
    kernel: CompiledKernel,
    stream: Option<UnixStream>,
) -> Result<u8> {
    let net_offload = kernel.is_linux();
    let CompiledKernel { module, bytes } = kernel;
    let GuestConfig {
        checkpoint,
        profile,
        audio,
        serial,
        camera,
        display,
        vsock,
        mem: mib,
        cpus,
        append: cmdline,
        initrd,
        snapshot,
        data,
        data_template,
        size,
        input,
        input_delay,
        skip_embedded_initrd,
        disk: images,
        stats,
        jit,
    } = options;
    use sha2::Digest;
    let checkpoint_kernel = if checkpoint.enabled() {
        sha2::Sha256::digest(&bytes).into()
    } else {
        [0; 32]
    };
    let mut embedded_initrd = &[][..];
    let mut embedded_template = None;
    let mut embedded_args = "";
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::CustomSection(s) = payload? {
            match s.name() {
                "unkernel.datadisk" => embedded_template = Some(s.data()),
                "unkernel.initrd" => embedded_initrd = s.data(),
                "unkernel.cmdline" => embedded_args = std::str::from_utf8(s.data())?,
                _ => {}
            }
        }
    }
    let mut args = vec!["vmlinux".to_string()];
    let cmdline = cmdline.as_deref().unwrap_or(embedded_args);
    if !cmdline.is_empty() {
        args.push(cmdline.to_owned())
    }
    let initrd = match initrd {
        Some(p) => fs::read(p)?,
        None if skip_embedded_initrd => Vec::new(),
        None => embedded_initrd.to_vec(),
    };
    let mut disks = Vec::new();
    for spec in images {
        let ro = spec.ends_with(":ro");
        let path = spec.strip_suffix(":ro").unwrap_or(&spec);
        disks.push(Disk::open(path, ro, snapshot).with_context(|| format!("open {path}"))?);
    }
    if let Some(path) = data {
        let disk =
            unkernel_disk::open_data(&path, snapshot, data_template.as_deref(), embedded_template)
                .with_context(|| format!("open data disk {}", path.display()))?;
        disks.push(disk);
    }
    let engine = module.engine();
    let (tx, rx) = mpsc::channel(32);
    let wake = Wake::default();
    let tx = InputSender {
        tx,
        wake: wake.clone(),
    };
    let net = if let Some(stream) = stream {
        let mut reader = stream.try_clone()?;
        let sender = tx.clone();
        std::thread::spawn(move || {
            let mut read = || -> Result<()> {
                loop {
                    let mut header = [0; 4];
                    reader.read_exact(&mut header)?;
                    let size = u32::from_be_bytes(header) as usize;
                    ensure!(
                        (14..=65535).contains(&size),
                        "bad Ethernet frame length {size}"
                    );
                    let mut frame = vec![0; size];
                    reader.read_exact(&mut frame)?;
                    if sender.send(Event::Frame(frame)).is_err() {
                        return Ok(());
                    }
                }
            };
            if let Err(e) = (read)() {
                let _ = sender.send(Event::NetError(e.to_string()));
            }
        });
        Some(stream)
    } else {
        None
    };
    let mut store = Store::new(
        engine,
        Host {
            branch_network: (checkpoint.enabled() && net.is_some()).then(Default::default),
            checkpoint,
            checkpoint_kernel,
            audio,
            serial: serial.then(devices::Serial::default),
            camera: camera.then(Camera::default),
            display,
            jit: jit::Jit::new(jit, stats, 0),
            args,
            console_size: size.or_else(session::terminal_size).unwrap_or(0),
            rx,
            vsock,
            net_offload,
            net,
            disks,
            initrd,
            ..Host::empty(Instant::now())
        },
    );
    let mem_type = module
        .imports()
        .find_map(|i| match i.ty() {
            ExternType::Memory(t) => Some(t),
            _ => None,
        })
        .context("missing RAM import")?;
    if mem_type.is_shared() {
        let generic = module.get_export(prepare::CHECKPOINT_COUNTER).is_some()
            && store.data().checkpoint.enabled();
        ensure!(
            generic
                || !store.data().checkpoint.enabled()
                || (module.get_export("kw_resume").is_some()
                    && module.get_export("kw_secondary_resume").is_some()
                    && module
                        .imports()
                        .any(|i| i.module() == "unkernel" && i.name() == "wasm_snapshot_point")),
            "SMP checkpointing requires kernel park/resume or a checkpoint-prepared module; boot the original SMP kernel to prepare it"
        );
        let pages = u64::from(mib) * 16;
        ensure!(
            pages >= mem_type.minimum(),
            "--mem smaller than kernel minimum"
        );
        let ty = MemoryType::builder()
            .memory64(mem_type.is_64())
            .shared(true)
            .min(pages)
            .max(Some(pages))
            .build()?;
        let memory = wasmtime::SharedMemory::new(engine, ty)?;
        store.data_mut().smp = Some(Arc::new(smp::Machine {
            generic,
            freeze: Default::default(),
            module: module.clone(),
            memory,
            count: cpus,
            wake: wake.clone(),
            result: Default::default(),
        }));
    } else {
        ensure!(
            cpus == 1,
            "--cpus {cpus} requires a shared-memory SMP kernel"
        )
    }
    let instance = instantiate(&mut store, &module, mib)?;
    if let Some(machine) = &store.data().smp {
        let addr = store.data().irq.context("missing primary IRQ word")?;
        Ram::Shared(machine.memory.data()).word(addr)?;
        let _ = wake.0.set((machine.memory.clone(), addr));
    }
    if let Some(options) = profile {
        store.data_mut().profile = Some(profile::Profile::start(
            &mut store, instance, options, cpus,
        )?);
    }
    if size.is_none() {
        watch_size(tx.clone())?;
    }
    if let Some(socket) = store.data_mut().checkpoint.branch_socket.take() {
        branch::listen(socket, tx.clone())?;
    }
    if store.data().checkpoint.save.is_some() {
        let mut signal =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::user_defined1())?;
        if let Some(path) = std::env::var_os("UNKERNEL_API_CHECKPOINT_READY") {
            std::fs::File::create_new(path)?;
        }
        let sender = tx.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _=sender.tx.closed()=>break,
                    Some(_)=signal.recv()=> { if sender.tx.send(Event::Script(session::script::Action::Save)).await.is_err(){break} let _ = sender.wake.notify(2); }
                }
            }
        });
    }
    if let Some(script) = input {
        session::script::feed(script, input_delay, display, move |action| {
            tx.send(Event::Script(action)).is_ok()
        });
    } else {
        let interactive = io::stdin().is_terminal();
        std::thread::spawn(move || {
            let mut stdin = io::stdin().lock();
            let mut buf = [0u8; 4096];
            while let Ok(n) = stdin.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if interactive && buf[..n].contains(&0x1d) {
                    let _ = tx.send(Event::Quit);
                    break;
                }
                if tx.send(Event::Input(buf[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
    }
    let result = scheduler::run(&mut store, instance, None);
    if let Some(profile) = store.data_mut().profile.take() {
        profile.finish(&mut store)?;
    }
    if result.is_ok() || store.data().exit.is_some() {
        crate::stats::collect(&mut store, instance);
    }
    if let Some(machine) = &store.data().smp {
        if let Some(code) = store.data().exit {
            machine.stop(Ok(code))
        } else if let Err(e) = &result {
            machine.stop(Err(format!("{e:#}")))
        }
        if let Some(r) = machine.result.get() {
            return r.clone().map_err(anyhow::Error::msg);
        }
    }
    if let Some(code) = store.data().exit {
        return Ok(code);
    }
    result?;
    Ok(0)
}

fn instantiate(store: &mut Store<Host>, module: &Module, mib: u32) -> Result<wasmtime::Instance> {
    store.set_epoch_deadline(1);
    let mut linker = Linker::new(store.engine());
    scheduler::link(&mut linker)?;
    jit::link(&mut linker)?;
    for i in module.imports() {
        let name = i.name().to_owned();
        let ns = i.module().to_owned();
        match i.ty() {
            ExternType::Memory(t) if ns == "env" && name == "memory" => {
                if let Some(smp) = &store.data().smp {
                    linker.define(&*store, &ns, &name, smp.memory.clone())?;
                    continue;
                }
                let pages = mib.checked_mul(16).context("memory too large")?;
                ensure!(
                    u64::from(pages) >= t.minimum(),
                    "--mem is smaller than kernel minimum"
                );
                let ty = if t.is_64() {
                    MemoryType::new64(pages.into(), Some(pages.into()))
                } else {
                    MemoryType::new(pages, Some(pages))
                };
                let mem = Memory::new(&mut *store, ty)?;
                store.data_mut().memory = Some(mem);
                linker.define(&*store, &ns, &name, mem)?;
            }
            ExternType::Func(_)
                if ns == "unkernel"
                    && matches!(
                        name.as_str(),
                        "wasm_switch_to"
                            | "kw_host_jit_caps"
                            | "kw_host_jit_compile"
                            | "kw_host_jit_free"
                    ) => {}
            ExternType::Func(ty) => {
                // Wasmtime initializes dynamic result slots with placeholders.
                let types: Vec<_> = ty.results().collect();
                linker.func_new(i.module(), i.name(), ty, move |c, p, r| {
                    for (slot, ty) in r.iter_mut().zip(&types) {
                        *slot = Val::default_for_ty(ty)
                            .ok_or_else(|| wasmtime::Error::msg("unsupported kernel return type"))?
                    }
                    import(&ns, &name, c, p, r).map_err(wasmtime::Error::from_anyhow)
                })?;
            }
            _ => bail!("unsupported import {ns}.{name}"),
        }
    }
    let instance = linker.instantiate(&mut *store, module)?;
    let global = instance
        .get_global(&mut *store, "wasm_host_irqs")
        .context("missing wasm_host_irqs")?;
    store.data_mut().irq = Some(match global.get(&mut *store) {
        Val::I64(n) => usize::try_from(n)?,
        Val::I32(n) => n as u32 as usize,
        _ => bail!("invalid IRQ address"),
    });
    if let Some(global) = instance.get_global(&mut *store, "__wasm_init_memory_flag") {
        let addr = match global.get(&mut *store) {
            Val::I64(n) => usize::try_from(n)?,
            Val::I32(n) => n as u32 as usize,
            _ => bail!("invalid initialization flag"),
        };
        store.data_mut().init_flag = Some(addr);
    }
    if store.data().cpu != 0 {
        store.data_mut().irq = None
    }
    Ok(instance)
}

fn watch_size(tx: InputSender) -> Result<()> {
    if session::terminal_size().is_none() {
        return Ok(());
    }
    let mut signal = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())?;
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tx.tx.closed() => break,
                event = signal.recv() => if event.is_none() { break },
            }
            if let Some(size) = session::terminal_size() {
                if tx.tx.send(Event::Resize(size)).await.is_err() {
                    break;
                }
                let _ = tx.wake.notify(2);
            }
        }
    });
    Ok(())
}
