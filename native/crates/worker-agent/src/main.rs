// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
mod assets;
mod service;
use anyhow::{Context, Result, anyhow, bail, ensure};
use clap::Parser;
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    io::Write,
    net::TcpListener,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use url::Url;

#[derive(Parser)]
#[command(about = "Prepare and connect a private Unkernel worker")]
struct Args {
    #[arg(long, default_value = "https://ssh.tsiry-sandratraina.com")]
    origin: String,
    #[arg(long)]
    state: Option<PathBuf>,
    #[arg(long,value_parser=["wasmtime","workerd","storage"])]
    runtime: Option<String>,
    #[arg(long)]
    workdir: Option<PathBuf>,
    #[arg(long)]
    prepare_only: bool,
    #[arg(long)]
    foreground: bool,
}
fn checked(cmd: &mut Command) -> Result<()> {
    let status = cmd.status()?;
    ensure!(
        status.success(),
        "{} failed ({status})",
        cmd.get_program().to_string_lossy()
    );
    Ok(())
}
fn output(cmd: &mut Command) -> Result<String> {
    let r = cmd.stderr(Stdio::inherit()).output()?;
    ensure!(
        r.status.success(),
        "{} failed ({})",
        cmd.get_program().to_string_lossy(),
        r.status
    );
    Ok(String::from_utf8(r.stdout)?.trim().into())
}
fn which_in(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    env::split_paths(path).map(|p| p.join(name)).find(|p| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}
fn which(name: &str) -> Option<PathBuf> {
    which_in(name, &env::var_os("PATH")?)
}
fn atomic(path: &Path, data: &[u8], mode: u32) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(path.parent().context("parent directory")?)?;
    f.write_all(data)?;
    f.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    Ok(())
}
fn admin(program: &str, args: &[&str]) -> Result<()> {
    let mut cmd = if unsafe { libc::geteuid() } == 0 {
        Command::new(program)
    } else {
        let helper = which("sudo")
            .or_else(|| which("doas"))
            .context("sudo or doas is required")?;
        let mut c = Command::new(helper);
        c.arg(program);
        c
    };
    checked(cmd.args(args))
}
fn ssh_path(p: &Path) -> Result<String> {
    let s = p.to_str().context("SSH path encoding")?;
    ensure!(
        !s.contains(['\n', '\r', '"', '\\', '%', '$']),
        "Unsupported character in SSH path"
    );
    Ok(format!("\"{s}\""))
}
fn port() -> Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}
fn http(timeout: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .into()
}
fn hex_id(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn validate<'a>(reg: &'a Value, origin: &str) -> Result<(u16, &'a str)> {
    let port = reg["port"]
        .as_u64()
        .and_then(|p| u16::try_from(p).ok())
        .filter(|p| *p != 0)
        .context("invalid gateway port")?;
    ensure!(reg["origin"] == origin, "Worker belongs to another gateway");
    let host = reg["host_key"].as_str().context("missing host key")?;
    ensure!(
        !host.contains(['\r', '\n'])
            && host.starts_with("ssh-ed25519 ")
            && host.split_whitespace().count() >= 2,
        "invalid gateway host key"
    );
    Ok((port, host))
}
struct Process(Child);
impl Process {
    fn spawn(cmd: &mut Command) -> Result<Self> {
        Ok(Self(cmd.process_group(0).spawn()?))
    }
    fn alive(&mut self) -> Result<bool> {
        Ok(self.0.try_wait()?.is_none())
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let pid = self.0.id() as i32;
        if self.0.try_wait().is_ok_and(|v| v.is_some()) {
            return;
        }
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        for _ in 0..100 {
            if self.0.try_wait().is_ok_and(|v| v.is_some()) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        let _ = self.0.wait();
    }
}
fn shim() -> Result<()> {
    let state = PathBuf::from(env::var_os("UNKERNEL_PRIVATE_STATE").context("worker state")?);
    let real = env::var_os("UNKERNEL_PRIVATE_SSH").context("SSH executable")?;
    let args: Vec<_> = env::args_os().skip(1).collect();
    let mut cmd = Command::new(real);
    cmd.arg("-F").arg(state.join("ssh_config")).args(&args);
    if args.iter().any(|a| a == "sandbox-enrollment") && args.iter().any(|a| a == "enroll") {
        let mut data: Value = serde_json::from_str(&output(&mut cmd)?)?;
        let port: u16 = fs::read_to_string(state.join("control-port"))?
            .trim()
            .parse()?;
        data["server"] = json!(format!("http://127.0.0.1:{port}"));
        println!("{}", serde_json::to_string(&data)?);
        return Ok(());
    }
    Err(cmd.exec().into())
}
fn run() -> Result<()> {
    if Path::new(&env::args_os().next().unwrap_or_default())
        .file_name()
        .is_some_and(|s| s == "ssh")
    {
        return shim();
    }
    let args = Args::parse();
    let origin = Url::parse(&args.origin)?;
    ensure!(
        origin.scheme() == "https"
            && origin.host().is_some()
            && origin.username().is_empty()
            && origin.password().is_none()
            && origin.path() == "/"
            && origin.query().is_none()
            && origin.fragment().is_none(),
        "An HTTPS gateway origin is required"
    );
    let host = origin.host_str().unwrap();
    unsafe {
        libc::umask(0o077);
    }
    let home = PathBuf::from(env::var_os("HOME").context("HOME")?);
    let state = args
        .state
        .unwrap_or_else(|| home.join(if args.runtime.as_deref()==Some("storage"){".local/state/unkernel-storage"}else{".local/state/unkernel-private"}));
    fs::create_dir_all(&state)?;
    let state = state.canonicalize()?;
    let lock = File::options()
        .create(true)
        .append(true)
        .open(state.join("agent.lock"))?;
    lock.try_lock()
        .context("Worker state is locked by an existing agent")?;
    let registration = state.join("registration.json");
    let saved = if registration.exists() {
        let r: Value = serde_json::from_slice(&fs::read(&registration)?)?;
        validate(&r, &args.origin)?;
        Some(r)
    } else {
        None
    };
    let runtime_file = state.join("runtime");
    let prev = if runtime_file.exists() {
        Some(fs::read_to_string(&runtime_file)?.trim().to_owned())
    } else if saved.is_some() || state.join("machines.sqlite3").exists() {
        Some("wasmtime".into())
    } else {
        None
    };
    let runtime = args
        .runtime
        .as_deref()
        .or(prev.as_deref())
        .unwrap_or("workerd");
    ensure!(
        matches!(runtime, "workerd" | "wasmtime" | "storage") && prev.as_deref().is_none_or(|s| s == runtime),
        "Existing worker runtime must be preserved"
    );
    let location = state.join("asset-directory");
    let work = if let Some(dir) = args.workdir {
        dir
    } else if location.exists() {
        PathBuf::from(fs::read_to_string(&location)?)
    } else if Path::new("vendor/build/bundle/unkernel.wasm").is_file() {
        env::current_dir()?
    } else {
        state.join("workdir")
    };
    fs::create_dir_all(&work)?;
    let work = work.canonicalize()?;
    let mut cmd = assets::prepare(&state, &work, runtime, &home)?;
    atomic(&runtime_file, runtime.as_bytes(), 0o600)?;
    atomic(&location, work.as_os_str().as_encoded_bytes(), 0o600)?;
    if args.prepare_only {
        println!("Worker preparation complete.");
        return Ok(());
    }
    let install = !args.foreground;
    if saved.is_some() && install {
        return service::install(&state, &args.origin, lock);
    }
    let key = state.join("worker_ed25519");
    if !key.exists() {
        checked(
            Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(&key),
        )?;
    }
    let secret = state.join("api-token");
    if !secret.exists() {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|e| anyhow!("{e}"))?;
        atomic(&secret, hex::encode(bytes).as_bytes(), 0o600)?;
    }
    let token = fs::read_to_string(secret)?;
    ensure!(hex_id(&token, 64), "Invalid saved worker token");
    let port = port()?;
    let mut control = self::port()?;
    while control == port {
        control = self::port()?;
    }
    let bind = format!("127.0.0.1:{port}");
    let ssh = which("ssh").context("OpenSSH client")?;
    let bin = state.join("bin");
    fs::create_dir_all(&bin)?;
    let tmp = bin.join(format!("ssh.{}", std::process::id()));
    std::os::unix::fs::symlink(env::current_exe()?, &tmp)?;
    fs::rename(tmp, bin.join("ssh"))?;
    let child_path = cmd
        .get_envs()
        .find_map(|(k, v)| {
            if k == "PATH" {
                v.map(|p| p.to_owned())
            } else {
                None
            }
        })
        .unwrap_or_else(|| env::var_os("PATH").unwrap_or_default());
    let paths = std::iter::once(bin).chain(env::split_paths(&child_path));
    cmd.current_dir(work)
        .env("PATH", env::join_paths(paths)?)
        .env("UNKERNEL_PRIVATE_SSH", &ssh)
        .env("UNKERNEL_PRIVATE_STATE", &state)
        .env("UNKERNEL_API_TOKEN", &token)
        .env("UNKERNEL_SSH_TAILNET_BROKER", "sandbox-enrollment");
    if runtime == "workerd" {
        cmd.arg(format!("--socket-addr=api={bind}"));
    } else {
        cmd.args(["--listen", &bind]);
    }
    let done = Arc::new(AtomicBool::new(false));
    for signal in [libc::SIGINT, libc::SIGTERM] {
        signal_hook::flag::register(signal, done.clone())?;
    }
    let mut api = Process::spawn(&mut cmd)?;
    let mut identity = None;
    let local = http(2);
    for _ in 0..1500 {
        ensure!(
            api.alive()? && !done.load(Ordering::Relaxed),
            "Worker API stopped during startup"
        );
        if let Ok(mut r) = local
            .get(format!("http://{bind}/v1/ssh-node"))
            .header("Authorization", format!("Bearer {token}"))
            .call()
        {
            let j: Value = r.body_mut().read_json()?;
            let id = j["id"].as_str().context("missing API identity")?;
            ensure!(hex_id(id, 32), "invalid API identity");
            identity = Some(id.to_owned());
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    let identity = identity.context("Worker API did not start")?;
    let reg = if let Some(reg) = saved {
        reg
    } else {
        let pubkey = fs::read_to_string(key.with_extension("pub"))?;
        loop {
            let ticket = rpassword::prompt_password("Single-use enrollment token: ")?;
            let body = json!({"ticket":ticket.trim(),"storage_only":runtime=="storage","identity":identity,"token":token,"public_key":pubkey.trim()});
            match http(15)
                .post(
                    origin
                        .join("/v1/workspaces/private-worker/enroll")?
                        .as_str(),
                )
                .send_json(&body)
            {
                Ok(mut res) => {
                    let mut r: Value = res.body_mut().read_json()?;
                    r["origin"] = json!(args.origin);
                    validate(&r, &args.origin)?;
                    atomic(&registration, &serde_json::to_vec(&r)?, 0o600)?;
                    break r;
                }
                Err(ureq::Error::StatusCode(401)) => {
                    eprintln!("Enrollment token rejected. Generate a fresh one in the dashboard.")
                }
                Err(e) => return Err(e.into()),
            }
        }
    };
    if install {
        drop(api);
        return service::install(&state, &args.origin, lock);
    }
    let (remote, host_key) = validate(&reg, &args.origin)?;
    let known = state.join("known_hosts");
    atomic(
        &known,
        format!("byoc-gateway {host_key}\n").as_bytes(),
        0o600,
    )?;
    let config = state.join("ssh_config");
    atomic(&config,format!("Host sandbox-enrollment\n HostName {host}\n Port 22022\n User unkernel-byoc\n IdentityFile {}\n UserKnownHostsFile {}\n HostKeyAlias byoc-gateway\n IdentitiesOnly yes\n BatchMode yes\n StrictHostKeyChecking yes\n ServerAliveInterval 10\n ServerAliveCountMax 3\n",ssh_path(&key)?,ssh_path(&known)?).as_bytes(),0o600)?;
    atomic(
        &state.join("control-port"),
        control.to_string().as_bytes(),
        0o600,
    )?;
    println!("Private worker agent running.");
    while !done.load(Ordering::Relaxed) && api.alive()? {
        let mut tunnel = Process::spawn(Command::new(&ssh).arg("-F").arg(&config).args([
            "-NT",
            "-oExitOnForwardFailure=yes",
            "-R",
            &format!("127.0.0.1:{remote}:{bind}"),
            "-L",
            &format!("127.0.0.1:{control}:127.0.0.1:28448"),
            "sandbox-enrollment",
        ]))?;
        while !done.load(Ordering::Relaxed) && api.alive()? && tunnel.alive()? {
            thread::sleep(Duration::from_millis(300));
        }
        drop(tunnel);
        if !done.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_secs(2));
        }
    }
    ensure!(done.load(Ordering::Relaxed), "Worker API exited");
    Ok(())
}
fn main() {
    if let Err(error) = run() {
        eprintln!("Worker setup: {error:#}");
        std::process::exit(1)
    }
}
