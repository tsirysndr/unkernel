// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

mod assets;
mod branch;
mod managed;
mod preset;
mod session;
use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use std::os::unix::fs::PermissionsExt;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, Instant},
};
use unkernel_console::Terminal;
use unkernel_kernel as prepare;
use unkernel_net as network;
use unkernel_runtime::{GuestConfig, boot, load_kernel};

#[derive(Parser)]
#[command(about = "Native Wasmtime host for unkernel kernels")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List running managed machines.
    Ps(managed::Api),
    /// List every managed machine.
    #[command(visible_alias = "ls")]
    List(managed::Api),
    /// Start a managed machine by name or ID.
    Start(managed::Target),
    /// Stop a managed machine by name or ID.
    Stop(managed::Target),
    /// Open a new interactive PTY on a managed machine.
    #[command(visible_alias = "sh")]
    Shell(managed::Target),
    #[command(hide = true)]
    NetworkHelper { backend: network::Backend },
    /// Create a Wasmtime-ready module (requires Binaryen wasm-opt).
    Prepare {
        kernel: PathBuf,
        /// Instrument a BSD or Darwin SMP kernel for live checkpoints.
        #[arg(long)]
        smp_checkpoint: bool,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Prepare and compile a kernel for later boots without starting a guest.
    Precompile { kernel: PathBuf },
    /// Boot an unkernel kernel and its root filesystem with automatic setup.
    Boot(preset::Boot),
    /// Run a program on an already booted Linux guest over a private Unix socket.
    Exec(session::Exec),
    /// Fetch an HTTP response body from a server on guest loopback.
    Fetch {
        #[arg(long)]
        socket: PathBuf,
        url: String,
    },
    /// Branch the live RAM and disk state of a running guest.
    Branch(branch::Branch),
    /// Serve the authenticated machine lifecycle REST API.
    Serve(unkernel_api::Options),
    /// Serve per-key guest shells over SSH using the machine API.
    SshServer(unkernel_ssh::Options),
    /// Join a worker machine API to this SSH gateway.
    Join(unkernel_ssh::Join),
    #[command(hide = true)]
    ApiWorker(unkernel_api::Worker),
    /// Boot a prepared kernel.
    Run(Run),
}

fn parse_vsock_forward(value: &str) -> Result<(u16, u32)> {
    let (host, guest) = value
        .split_once(':')
        .ok_or_else(|| anyhow::anyhow!("expected HOSTPORT:VSOCKPORT"))?;
    let (host, guest) = (host.parse()?, guest.parse()?);
    ensure!(host != 0 && guest != u32::MAX, "invalid forwarding port");
    Ok((host, guest))
}

#[derive(clap::Args, Default)]
pub struct SessionOptions {
    #[command(flatten)]
    pub tailnet: network::Tailnet,
    /// Route guest TCP and UDP through a Wisp v1 WebSocket relay. Repeat to race relays.
    #[arg(long, value_name = "URL", conflicts_with = "net")]
    pub net_wisp: Vec<String>,
    /// Mount a host directory in a guest with kwvsock and kwbox. Repeat for more directories.
    #[arg(
        long,
        value_name = "HOSTDIR:/GUESTPATH[:ro]",
        conflicts_with = "no_vsock"
    )]
    pub mount: Vec<unkernel_runtime::Mount>,
    /// Disable the guest vsock transport.
    #[arg(long)]
    pub no_vsock: bool,
    /// Forward host TCP to guest Ethernet in user/Wisp mode, or to guest loopback over vsock.
    #[arg(long, value_name = "HOSTPORT:GUESTPORT")]
    pub forward: Vec<network::Forward>,
    /// Forward host TCP to guest loopback over vsock with any Ethernet backend.
    #[arg(long, value_name = "HOSTPORT:GUESTPORT", conflicts_with = "no_vsock")]
    pub forward_loopback: Vec<network::Forward>,
    /// Serve guest loopback connections and Linux kwtty sessions on a Unix socket inside an owner-only directory.
    #[arg(long, value_name = "SOCKET", conflicts_with = "no_vsock")]
    pub control: Option<PathBuf>,
    /// Forward localhost TCP directly to a guest AF_VSOCK stream listener.
    #[arg(long, value_name = "HOSTPORT:VSOCKPORT", value_parser = parse_vsock_forward, conflicts_with = "no_vsock")]
    pub vsock_forward: Vec<(u16, u32)>,
    /// Set the IPv4 user network and DHCP interface MTU (576–1500).
    #[arg(long, value_parser = clap::value_parser!(u16).range(576..=1500))]
    pub net_mtu: Option<u16>,
    /// Write a new JSON histogram of guest PC samples at shutdown.
    #[arg(long)]
    pub profile: Option<PathBuf>,
    /// Resolve sampled file offsets against ELF symbols in a copy of the guest root.
    #[arg(long, requires = "profile")]
    pub profile_root: Option<PathBuf>,
    /// Time samples per second per CPU (shared-memory kernel).
    #[arg(long, requires="profile", value_parser=clap::value_parser!(u32).range(..=10000))]
    pub profile_hz: Option<u32>,
    /// Guest instructions between PC samples (zero disables instruction sampling).
    #[arg(long, requires = "profile")]
    pub profile_insns: Option<u64>,
    /// Print per-CPU guest JIT counters on exit.
    #[arg(long)]
    pub stats: bool,
    /// Enable repeatable live branches (interpreter; SMP requires guest park/resume support).
    #[arg(long, conflicts_with = "persist_disks")]
    pub branchable: bool,
    /// Save a live native checkpoint on SIGUSR1 or the {save} scripted input token.
    #[arg(long, value_name = "FILE")]
    pub save: Option<PathBuf>,
    /// Resume a checkpoint with matching kernel, disks, RAM and network mode.
    #[arg(long, value_name = "FILE")]
    pub restore: Option<PathBuf>,
    /// Keep guest disk writes in memory until exit (default).
    #[arg(long)]
    pub snapshot: bool,
    /// Write guest changes back to writable local disk images.
    #[arg(long, conflicts_with_all = ["snapshot", "save", "restore"])]
    pub persist_disks: bool,
    /// Attach a data image, seeded from a template if missing.
    #[arg(long)]
    pub data: Option<PathBuf>,
    /// Sparse image template to use when creating the data disk.
    #[arg(long, requires = "data")]
    pub data_template: Option<PathBuf>,
    /// Stop after this many seconds (exit code 124). Zero disables the limit.
    #[arg(long, default_value_t=0, value_parser=clap::value_parser!(u64).range(..=u32::MAX as u64))]
    pub timeout: u64,
    /// Type text into the guest console. Use \n for Enter, ^C for interrupt and {N} for delays.
    #[arg(long)]
    pub input: Option<String>,
    /// Initial delay before scripted console input, in seconds.
    #[arg(long, default_value="0", value_parser=unkernel_console::duration)]
    pub input_delay: Duration,
    /// Expose a headless Linux framebuffer (default 640x480).
    #[arg(long, num_args=0..=1, require_equals=true, default_missing_value="640x480", value_parser=unkernel_console::size)]
    pub display: Option<u32>,
    /// Expose four Linux serial ports with a loopback on ttyACM0.
    #[arg(long)]
    pub serial: bool,
    /// Expose a synthetic raw V4L2 camera.
    #[arg(long)]
    pub camera: bool,
    /// Expose a guest sound card and discard playback.
    #[arg(long)]
    pub sound: bool,
    /// Record guest playback in a new stereo 48 kHz PCM WAV file.
    #[arg(long)]
    pub sound_wav: Option<PathBuf>,
    /// Provide a 440 Hz capture tone.
    #[arg(long, conflicts_with = "sound_in_wav")]
    pub sound_in: bool,
    /// Supply capture audio from an 8-bit or 16-bit PCM WAV file.
    #[arg(long)]
    pub sound_in_wav: Option<PathBuf>,
    /// Set the guest terminal dimensions, e.g. 100x40.
    #[arg(long, value_parser=unkernel_console::size)]
    pub size: Option<u32>,
}

#[derive(clap::Args)]
struct Run {
    #[command(flatten)]
    session: SessionOptions,
    /// Compile hot guest AArch64 code with Wasmtime.
    #[arg(long, overrides_with = "no_jit")]
    jit: bool,
    /// Run guest code with kwemu's interpreter (default).
    #[arg(long, overrides_with = "jit")]
    no_jit: bool,
    kernel: PathBuf,
    /// Guest CPUs. Counts above one require the SMP kernel build.
    #[arg(long, env="UNKERNEL_GUEST_CPUS", default_value_t=1, value_parser=clap::value_parser!(u32).range(1..=256))]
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
    /// Ethernet backend (default: user networking, or the saved mode on restore).
    #[arg(long, value_enum, conflicts_with_all = ["net_socket", "tailnet"])]
    net: Option<network::Backend>,
    /// Connect Ethernet to a QEMU length-prefixed Unix stream (e.g. passt).
    #[arg(long, conflicts_with_all = ["net_wisp", "tailnet", "net_mtu"])]
    net_socket: Option<PathBuf>,
}

async fn run(options: Run) -> Result<u8> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let timeout = options.session.timeout;
    let stats = options
        .session
        .stats
        .then(unkernel_runtime::stats::JitStats::default);
    let jit_enabled = options.jit;
    let session = async {
        let path = assets::local(options.kernel.clone())?;
        let start = Instant::now();
        let checkpointing = options.session.branchable
            || options.session.save.is_some()
            || options.session.restore.is_some();
        let mut socket_dir = None;
        let branch_socket = if checkpointing {
            if let Some(socket) = std::env::var_os("UNKERNEL_API_BRANCH_SOCKET") {
                Some(PathBuf::from(socket))
            } else if options.session.branchable {
                let dir = tempfile::Builder::new()
                    .permissions(fs::Permissions::from_mode(0o700))
                    .tempdir()?;
                let socket = dir.path().join("branch.sock");
                socket_dir = Some(dir);
                Some(socket)
            } else {
                None
            }
        } else {
            None
        };
        let _socket_dir = socket_dir;
        if checkpointing {
            ensure!(
                !options.jit && options.session.profile.is_none(),
                "native checkpoints require interpreter mode without profiling"
            );
            ensure!(
                matches!(
                    options.net,
                    None | Some(network::Backend::None | network::Backend::User)
                ) && options.net_socket.is_none()
                    && !options.session.tailnet.enabled()
                    && options.session.net_wisp.is_empty()
                    && options.session.forward.is_empty()
                    && options.session.mount.is_empty()
                    && options.session.vsock_forward.is_empty()
                    && options.session.forward_loopback.is_empty()
                    && options.session.control.is_none()
                    && !options.session.serial
                    && !options.session.camera
                    && options.session.display.is_none()
                    && !options.session.sound
                    && !options.session.sound_in
                    && options.session.sound_wav.is_none()
                    && options.session.sound_in_wav.is_none(),
                "native checkpoints support console, block devices and isolated --net=user networking without forwards or external backends"
            );
            if let Some(path) = &options.session.save {
                ensure!(!path.exists(), "checkpoint destination already exists");
            }
        }
        let mut load = tokio::task::spawn_blocking(move || {
            unkernel_runtime::load_for_session(path, checkpointing)
        });
        let kernel = loop {
            tokio::select! {
                result = &mut load => break result??,
                _ = tokio::time::sleep(Duration::from_secs(10)) => {
                    eprintln!("Loading kernel with Wasmtime ({}s elapsed)...", start.elapsed().as_secs());
                }
            }
        };
        let api_console =
            std::env::var_os("UNKERNEL_API_CONSOLE_SOCKET").filter(|_| !options.session.no_vsock);
        let use_vsock = kernel.imports("wasm_driver_vsock_init")
            && !options.session.no_vsock
            && (!checkpointing || api_console.is_some());
        let guest_mounts = kernel.imports("wasm_driver_9p_mount");
        let kwtty = kernel.is_linux();
        anyhow::ensure!(
            options.session.mount.is_empty() || (use_vsock && (kwtty || guest_mounts)),
            "--mount requires guest vsock and either Linux kwtty or kernel-managed 9P mounts"
        );
        ensure!(
            use_vsock || options.session.vsock_forward.is_empty(),
            "--vsock-forward requires guest vsock support"
        );
        ensure!(
            use_vsock || options.session.forward_loopback.is_empty(),
            "--forward-loopback requires guest vsock support"
        );
        ensure!(
            options.session.control.is_none() || use_vsock,
            "--control requires guest vsock support"
        );
        let mut forwards = options.session.forward;
        let backend = options.net.unwrap_or(if options.net_socket.is_some() {
            network::Backend::None
        } else {
            network::Backend::User
        });
        let ethernet_forward = options.net_socket.is_none()
            && !options.session.tailnet.enabled()
            && (backend == network::Backend::User || !options.session.net_wisp.is_empty());
        let offline_forward = backend == network::Backend::None
            && options.net_socket.is_none()
            && !options.session.tailnet.enabled()
            && options.session.net_wisp.is_empty();
        ensure!(
            !offline_forward || forwards.is_empty() || use_vsock,
            "--net none --forward requires guest vsock support"
        );
        let mut vsock = if use_vsock {
            let mut ports: Vec<_> = options
                .session
                .forward_loopback
                .iter()
                .map(|f| f.ports())
                .collect();
            if offline_forward || (kwtty && !ethernet_forward) {
                ports.extend(forwards.drain(..).map(|f| f.ports()));
            }
            Some(unkernel_runtime::Vsock::new(
                options.session.mount,
                &ports,
                &options.session.vsock_forward,
                if kernel.imports("wasm_driver_9p_status") {
                    unkernel_runtime::MountMode::GuestRc
                } else if guest_mounts {
                    unkernel_runtime::MountMode::Kernel
                } else {
                    unkernel_runtime::MountMode::Kwtty
                },
            )?)
        } else {
            None
        };
        let _api_console = if let Some(path) = api_console.filter(|_| use_vsock) {
            let (guard, listener) = session::listen(path.into())?;
            vsock.as_mut().unwrap().serve_kwtty(listener)?;
            Some(guard)
        } else {
            None
        };
        let _control = if let Some(path) = options.session.control {
            let (guard, listener) = session::listen(path)?;
            vsock.as_mut().unwrap().serve_kwtty(listener)?;
            Some(guard)
        } else {
            None
        };
        let (_network, stream) = network::connect_with_options(
            backend,
            options.net_socket.as_deref(),
            &options.session.net_wisp,
            &options.session.tailnet,
            options.session.net_mtu,
            &forwards,
        )
        .await?;
        let _terminal = Terminal::enter()?;
        let audio = unkernel_runtime::Audio::new(
            options.session.sound,
            options.session.sound_in,
            options.session.sound_in_wav.as_deref(),
            options.session.sound_wav.as_deref(),
        )?;
        let profile = options
            .session
            .profile
            .map(|path| unkernel_runtime::profile::Options {
                path,
                root: options.session.profile_root,
                hz: options.session.profile_hz.unwrap_or(1000),
                period: options.session.profile_insns.unwrap_or(1_000_000),
            });
        let guest = GuestConfig {
            profile,
            audio,
            camera: options.session.camera,
            serial: options.session.serial,
            display: options.session.display.map(|size| size.rotate_left(16)),
            vsock,
            cpus: options.cpus,
            mem: options.mem,
            append: options.append,
            initrd: options.initrd.map(assets::local).transpose()?,
            skip_embedded_initrd: options.skip_embedded_initrd,
            disk: options.disk,
            jit: options.jit,
            stats: stats.clone(),
            snapshot: !options.session.persist_disks,
            checkpoint: unkernel_runtime::checkpoint::Options {
                consume_restore: options.session.persist_disks && options.session.restore.is_some(),
                inherit_network: options.net.is_none() && options.session.net_mtu.is_none(),
                branch_socket,
                save: options.session.save,
                restore: options.session.restore,
            },
            data: options.session.data,
            data_template: options.session.data_template,
            size: options.session.size,
            input: options.session.input,
            input_delay: options.session.input_delay,
        };
        tokio::task::spawn_blocking(move || boot(guest, kernel, stream)).await?
    };
    let result = tokio::select! {
        code = session => code,
        _ = tokio::time::sleep(Duration::from_secs(timeout)), if timeout != 0 => Ok(124),
        _ = term.recv() => Ok(143),
        _ = interrupt.recv() => Ok(130),
        _ = hangup.recv() => Ok(129),
    };
    if let Some(report) = stats {
        for (cpu, s) in report.snapshot() {
            let state = if !jit_enabled {
                "disabled"
            } else if !s.requested && s.installed == 0 && s.failed == 0 {
                "unused"
            } else {
                "enabled"
            };
            eprintln!(
                "[jit cpu{cpu}] {state} installed={} reused={} failed={} freed={} live={} peak_live={} install_ms={:.2}",
                s.installed,
                s.reused,
                s.failed,
                s.freed,
                s.live,
                s.peak_live,
                s.install_time.as_secs_f64() * 1000.0
            );
            if let Some(k) = s.guest {
                let share = 100.0 * k.compiled as f64 / k.retired.max(1) as f64;
                eprintln!(
                    "[kwemu cpu{cpu}] retired={} compiled={} share={share:.2}% handbacks={} entries={} side={} direct={} indirect={} stops={} exit_handbacks={} region_side_exits={}",
                    k.retired,
                    k.compiled,
                    k.handbacks,
                    k.entries,
                    k.side_exits,
                    k.direct,
                    k.indirect,
                    k.stops,
                    k.exit_handbacks,
                    k.region_side_exits
                );
                eprintln!(
                    "[kwemu blocks cpu{cpu}] blocks={} block_insns={} decoded={} slow_lookups={} revalidated={} resets={}",
                    k.blocks, k.block_insns, k.decoded, k.slow_lookups, k.revalidated, k.resets
                );
            }
        }
    }
    result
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

// Wait inside the supervised guest process so another machine can start, and a
// queued guest can be stopped without blocking its worker or the API service.
fn wait_for_boot_slot() -> Result<()> {
    use std::io::{ErrorKind, Read};
    use std::time::SystemTime;
    let Some(path) = std::env::var_os("UNKERNEL_API_BOOT_SPACING") else {
        return Ok(());
    };
    let mut gate = match fs::File::options().read(true).write(true).open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    gate.lock()?;
    let mut setting = String::new();
    gate.read_to_string(&mut setting)?;
    let interval = Duration::from_secs(setting.trim().parse()?);
    let elapsed = gate.metadata()?.modified()?.elapsed().unwrap_or_default();
    std::thread::sleep(interval.saturating_sub(elapsed));
    gate.set_modified(SystemTime::now())?;
    Ok(())
}

async fn command() -> Result<std::process::ExitCode> {
    let mut args: Vec<_> = std::env::args_os().collect();
    if args
        .get(1)
        .is_none_or(|arg| arg == "--os" || arg.as_encoded_bytes().starts_with(b"--os="))
    {
        args.insert(1, "boot".into());
    }
    let cli = Cli::parse_from(args);
    let result = match cli.command {
        Command::Fetch { socket, url } => {
            use http_body_util::{BodyExt, Full};
            let request = hyper::Request::get(url).body(Full::new(hyper::body::Bytes::new()))?;
            let mut response = unkernel_client::fetch(&socket, request).await?;
            let ok = response.status().is_success();
            while let Some(frame) = response.body_mut().frame().await {
                if let Ok(data) = frame?.into_data() {
                    std::io::stdout().write_all(&data)?;
                }
            }
            if ok { 0 } else { 1 }
        }
        Command::Ps(api) => {
            api.list(true)?;
            0
        }
        Command::List(api) => {
            api.list(false)?;
            0
        }
        Command::Start(target) => {
            target.action("start")?;
            0
        }
        Command::Stop(target) => {
            target.action("stop")?;
            0
        }
        Command::Shell(target) => {
            target.shell().await?;
            0
        }
        Command::Branch(options) => {
            options.run().await?;
            0
        }
        Command::ApiWorker(worker) => worker.run().await?,
        Command::Join(options) => {
            options.run().await?;
            0
        }
        Command::SshServer(options) => {
            unkernel_ssh::serve(options).await?;
            0
        }
        Command::Serve(options) => {
            unkernel_api::serve(
                options,
                |argv| {
                    let cli = Cli::try_parse_from(argv).map_err(|err| err.to_string())?;
                    Ok(match cli.command {
                        Command::Boot(boot) => {
                            boot.check_profile()?;
                            boot.session.save
                        }
                        Command::Run(run) => run.session.save,
                        _ => None,
                    })
                },
                preset::describe,
            )
            .await?;
            0
        }
        Command::Exec(options) => options.run()?,
        Command::Prepare {
            kernel,
            output,
            smp_checkpoint,
        } => {
            let kernel = assets::local(kernel)?;
            if output.exists() {
                ensure!(
                    fs::canonicalize(&kernel)? != fs::canonicalize(&output)?,
                    "prepare needs a separate output file"
                );
            }
            let prepared = if smp_checkpoint {
                prepare::prepare_smp(&kernel)?
            } else {
                prepare::prepare(&kernel)?
            };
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
            let kernel = assets::local(kernel)?;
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
        Command::Boot(mut options) => {
            if std::env::var_os("UNKERNEL_SSH_BRANCHABLE").is_some() && options.session.persist_disks {
                options.session.branchable = true;
                options.session.restore = std::env::var_os("UNKERNEL_SSH_RESUME").map(PathBuf::from);
            }
            wait_for_boot_slot()?;
            run(options.resolve()?).await?
        }
    };
    Ok(result.into())
}
