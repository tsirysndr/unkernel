// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod devices;
mod ethernet;
mod jit;
mod network;
mod prepare;
mod preset;
mod ram;
mod smp;
use ram::Ram;
mod scheduler;
mod wasi;

use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use devices::{Disk, block_submit, put};
use std::{
    collections::{HashSet, VecDeque},
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::mpsc};
use wasmtime::{
    Caller, Config, Engine, ExternType, Linker, Memory, MemoryType, Module, Store, Val,
};

#[derive(Parser)]
#[command(about = "Native Wasmtime host for unkernel kernels")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(hide = true)]
    NetworkHelper { backend: network::Backend },
    /// Create a Wasmtime-ready module (requires Binaryen wasm-opt).
    Prepare {
        kernel: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Prepare and compile a kernel for later boots without starting a guest.
    Precompile { kernel: PathBuf },
    /// Boot an unkernel kernel and its root filesystem with automatic setup.
    Boot(preset::Boot),
    /// Boot a prepared kernel.
    Run(Run),
}

#[derive(clap::Args)]
struct Run {
    /// Compile hot guest AArch64 code with Wasmtime.
    #[arg(long, overrides_with = "no_jit")]
    jit: bool,
    /// Run guest code with kwemu's interpreter (default).
    #[arg(long, overrides_with = "jit")]
    no_jit: bool,
    kernel: PathBuf,
    /// Guest CPUs. Counts above one require the SMP kernel build.
    #[arg(long, default_value_t=1, value_parser=clap::value_parser!(u32).range(1..=256))]
    cpus: u32,
    #[arg(long, default_value_t = 256)]
    mem: u32,
    #[arg(long)]
    append: Option<String>,
    #[arg(long)]
    initrd: Option<PathBuf>,
    #[arg(skip)]
    skip_embedded_initrd: bool,
    /// Attach a raw image in order. Append :ro for a read-only disk.
    #[arg(long)]
    disk: Vec<String>,
    /// Launch and manage the selected Ethernet backend.
    #[arg(long, value_enum, conflicts_with = "net_socket")]
    net: Option<network::Backend>,
    /// Connect Ethernet to a QEMU length-prefixed Unix stream (e.g. passt).
    #[arg(long)]
    net_socket: Option<PathBuf>,
}

enum Event {
    Input(Vec<u8>),
    Frame(Vec<u8>),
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
    jit: jit::Jit,
    scheduler: scheduler::Scheduler,
    smp: Option<Arc<smp::Machine>>,
    cpu: i32,
    init_flag: Option<usize>,
    started: HashSet<i32>,
    args: Vec<String>,
    boot: Instant,
    input: VecDeque<u8>,
    rx: mpsc::Receiver<Event>,
    net: Option<UnixStream>,
    net_offload: bool,
    frames: VecDeque<Vec<u8>>,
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
            smp: None,
            cpu: 0,
            init_flag: None,
            started: Default::default(),
            args: Vec::new(),
            boot,
            input: Default::default(),
            rx: mpsc::channel(1).1,
            eof: false,
            net: None,
            net_offload: false,
            frames: Default::default(),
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
            Event::Input(data) => self.input.extend(data),
            Event::Frame(data) => {
                if self.frames.len() < 128 {
                    self.frames.push_back(data)
                }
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
        if self.smp.as_ref().is_some_and(|m| m.result.get().is_some()) {
            bail!("another CPU stopped")
        }
        while let Ok(event) = self.rx.try_recv() {
            self.event(event)?
        }
        let bits =
            (u32::from(!self.input.is_empty()) << 1) | (u32::from(!self.frames.is_empty()) << 2);
        if bits != 0
            && let Some(p) = self.irq
        {
            b.raise(p, bits)?;
        }
        Ok(())
    }

    fn wait(&mut self, timeout: Option<Duration>) -> Result<()> {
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
            "wasm_stack_drop" => {
                h.scheduler.drop_stack(params[0].unwrap_i64());
                0
            }
            "wasm_driver_block_info" => {
                if let Some(d) = h.disks.get(params[0].unwrap_i32() as u32 as usize) {
                    let addr = params[1].unwrap_i64() as usize;
                    put(b, addr, &d.size.to_le_bytes())?;
                    put(
                        b,
                        addr + 8,
                        &(if d.readonly { 1u32 } else { 2 }).to_le_bytes(),
                    )?;
                    put(b, addr + 12, &512u32.to_le_bytes())?;
                    0
                } else {
                    -19
                }
            }
            "wasm_driver_block_submit" => {
                block_submit(b, &h.disks, params[0].unwrap_i64() as usize)? as i64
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
                    }
                    frame.len() as i64
                } else {
                    0
                }
            }
            "wasm_driver_virtio_init"
            | "wasm_driver_sound_init"
            | "wasm_driver_block_reap"
            | "wasm_driver_console_size" => 0,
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

fn load_kernel(path: PathBuf) -> Result<(Module, Vec<u8>)> {
    let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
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
    match wasmtime::Cache::new(wasmtime::CacheConfig::new()) {
        Ok(cache) => {
            config.cache(Some(cache));
        }
        Err(e) => eprintln!("Native code cache unavailable: {e}"),
    }
    let engine = Engine::new(&config)?;
    let module = Module::from_binary(&engine, &bytes)?;
    ensure!(
        module.get_export(prepare::STACK_MEMORY).is_some(),
        "run 'unkernel-native prepare' on the kernel first"
    );
    Ok((module, bytes))
}

fn boot(options: Run, module: Module, bytes: Vec<u8>, stream: Option<UnixStream>) -> Result<u8> {
    let Run {
        mem: mib,
        cpus,
        append: cmdline,
        initrd,
        skip_embedded_initrd,
        disk: images,
        jit,
        ..
    } = options;
    let mut embedded_initrd = &[][..];
    let mut embedded_args = "";
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::CustomSection(s) = payload? {
            match s.name() {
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
        let file = OpenOptions::new()
            .read(true)
            .write(!ro)
            .open(path)
            .with_context(|| format!("open {path}"))?;
        let meta = file.metadata()?;
        ensure!(meta.is_file(), "disk must be a raw image file");
        disks.push(Disk {
            file,
            size: meta.len(),
            readonly: ro,
        });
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
            jit: jit::Jit::new(jit),
            args,
            rx,
            net_offload: module.get_export("linux_banner").is_some(),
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
    let result = scheduler::run(&mut store, instance, None);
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

struct Terminal(Option<rustix::termios::Termios>);
impl Terminal {
    fn enter() -> Result<Self> {
        use rustix::termios::*;
        if !io::stdin().is_terminal() {
            return Ok(Self(None));
        }
        let old = tcgetattr(io::stdin())?;
        let mut raw = old.clone();
        raw.make_raw();
        tcsetattr(io::stdin(), OptionalActions::Now, &raw)?;
        Ok(Self(Some(old)))
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(t) = &self.0 {
            let _ =
                rustix::termios::tcsetattr(io::stdin(), rustix::termios::OptionalActions::Now, t);
        }
    }
}

async fn run(options: Run) -> Result<u8> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let session = async {
        let path = options.kernel.clone();
        let start = Instant::now();
        let mut load = tokio::task::spawn_blocking(move || load_kernel(path));
        let (module, bytes) = loop {
            tokio::select! {
                result = &mut load => break result??,
                _ = tokio::time::sleep(Duration::from_secs(10)) => {
                    eprintln!("Loading kernel with Wasmtime ({}s elapsed)...", start.elapsed().as_secs());
                }
            }
        };
        let (_network, stream) = network::connect(
            options.net.unwrap_or(network::Backend::None),
            options.net_socket.as_deref(),
        )
        .await?;
        let _terminal = Terminal::enter()?;
        tokio::task::spawn_blocking(move || boot(options, module, bytes, stream)).await?
    };
    tokio::select! {
        code = session => code,
        _ = term.recv() => Ok(143),
        _ = interrupt.recv() => Ok(130),
        _ = hangup.recv() => Ok(129),
    }
}

fn main() -> Result<std::process::ExitCode> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(command());
    // A signal can arrive while Cranelift is compiling on a blocking thread.
    // Session guards have restored the terminal and reaped the network helper.
    runtime.shutdown_background();
    result
}

async fn command() -> Result<std::process::ExitCode> {
    let result = match Cli::parse().command {
        Command::Prepare { kernel, output } => {
            if output.exists() {
                ensure!(
                    fs::canonicalize(&kernel)? != fs::canonicalize(&output)?,
                    "prepare needs a separate output file"
                );
            }
            let prepared = prepare::prepare(&kernel)?;
            let parent = output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            let mut temp = tempfile::NamedTempFile::new_in(parent)?;
            temp.write_all(&prepared)?;
            temp.persist(output)?;
            0
        }
        Command::Precompile { kernel } => {
            let path = preset::prepare_for_boot(kernel)?;
            eprintln!(
                "Compiling or loading cached native code for {}...",
                path.display()
            );
            load_kernel(path)?;
            0
        }
        Command::NetworkHelper { backend } => {
            network::supervise(backend)?;
            0
        }
        Command::Run(options) => run(options).await?,
        Command::Boot(options) => run(options.resolve()?).await?,
    };
    Ok(result.into())
}
