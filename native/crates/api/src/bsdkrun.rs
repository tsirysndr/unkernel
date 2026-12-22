// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{DiskMetadata, Error, GuestMetadata, Spec};
use anyhow::{Context, Result, bail, ensure};
use axum::extract::ws::{Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    process::Command,
};

fn image(guest: &str) -> Option<&'static str> {
    match guest {
        "alpine-vm" => Some("alpine:3.23"),
        "debian-vm" | "claude-vm" | "codex-vm" => Some("debian:trixie-slim"),
        "ubuntu-vm" => Some("ubuntu:24.04"),
        "arch-vm" => Some("archlinux:base"),
        "fedora-vm" => Some("fedora:44"),
        "opensuse-vm" => Some("registry.opensuse.org/opensuse/tumbleweed:latest"),
        "gentoo-vm" => Some("gentoo/stage3:amd64-openrc"),
        "slackware-vm" => Some("vbatts/slackware:current"),
        "freebsd-vm" => Some("freebsd"),
        "netbsd-vm" => Some("netbsd"),
        "openbsd-vm" => Some("openbsd"),
        // NixOS uses a prepared root. This reference labels its bsdkrun record.
        "nixos-vm" => Some("alpine:3.23"),
        _ => None,
    }
}

fn bsd(guest: &str) -> Option<&'static str> {
    match guest {
        "freebsd-vm" => Some("FreeBSD"),
        "netbsd-vm" => Some("NetBSD"),
        "openbsd-vm" => Some("OpenBSD"),
        _ => None,
    }
}

fn prepared_root(guest: &str) -> Option<PathBuf> {
    std::env::var_os("UNKERNEL_BSDKRUN_ROOTS").map(|root| PathBuf::from(root).join(guest))
}
const RESERVATION: u64 = 1 << 30;
const DOCKER_DISK_BYTES: u64 = 2 << 30;
const ROOT_OVERLAY_BYTES: u64 = 8 << 30;

fn volume(state: &Path, owner: &str) -> PathBuf {
    state.join("volumes").join(format!("uk-{owner}"))
}

fn data_disk(state: &Path, owner: &str) -> PathBuf {
    state.join("docker-disks").join(format!("uk-{owner}.img"))
}

pub(super) fn openbsd_root_disk(state: &Path, owner: &str) -> PathBuf {
    volume(state, owner).join("root.img")
}

pub(crate) fn has_branch_disks(state: &Path, owner: &str) -> bool {
    let root = volume(state, owner);
    (root.join("rootfs/.bsdkrun-init").is_file() && data_disk(state, owner).is_file())
        || (root.join(".unkernel-booted").is_file() && root.join("root.img").is_file())
}

pub(crate) async fn copy_branch_disks(state: &Path, owner: &str, child: &str) -> Result<()> {
    let stage = tempfile::Builder::new()
        .prefix(".branch-")
        .tempdir_in(state)?;
    let staged_volume = stage.path().join("volume");
    let staged_disk = stage.path().join("docker.img");
    let source_volume = volume(state, owner);
    let is_bsd = source_volume.join("root.img").is_file();
    let mut source = vec![(source_volume, staged_volume.clone())];
    if !is_bsd {
        source.push((data_disk(state, owner), staged_disk.clone()));
    }
    for (from, to) in source {
        let mut copy = Command::new("cp");
        if cfg!(target_os = "linux") {
            copy.args(["-a", "--reflink=auto", "--sparse=always"]);
        } else {
            copy.args(["-pR", "-c"]);
        }
        ensure!(
            copy.arg(from)
                .arg(to)
                .kill_on_drop(true)
                .status()
                .await?
                .success(),
            "could not copy sandbox disks"
        );
    }
    let disk = data_disk(state, child);
    let destination = volume(state, child);
    tokio::fs::create_dir(&destination).await?;
    if !is_bsd && let Err(error) = tokio::fs::hard_link(staged_disk, &disk).await {
        let _ = tokio::fs::remove_dir(&destination).await;
        return Err(error.into());
    }
    if let Err(error) = tokio::fs::rename(staged_volume, &destination).await {
        if !is_bsd {
            let _ = tokio::fs::remove_file(disk).await;
        }
        let _ = tokio::fs::remove_dir(destination).await;
        return Err(error.into());
    }
    Ok(())
}

pub(crate) async fn remove_branch_disks(state: &Path, owner: &str) -> Result<()> {
    let out = command()
        .env("BSDKRUN_STATE", state)
        .args(["ps", "-a", "--json"])
        .output()
        .await?;
    ensure!(out.status.success(), "could not list sandbox VMs");
    let name = format!("uk-{owner}");
    let machines: Vec<Vm> = serde_json::from_slice(&out.stdout)?;
    if let Some(machine) = machines.iter().find(|vm| vm.name.as_deref() == Some(&name)) {
        ensure!(
            command()
                .env("BSDKRUN_STATE", state)
                .args(["rm", &machine.id])
                .status()
                .await?
                .success(),
            "could not remove sandbox VM"
        );
    }
    let volume = volume(state, owner);
    if volume.is_dir() {
        ensure!(
            command()
                .env("BSDKRUN_STATE", state)
                .args(["volume", "rm", &name])
                .status()
                .await?
                .success(),
            "could not remove sandbox root"
        );
    }
    crate::unlink_branch_file(&data_disk(state, owner))
}

async fn docker_disk(state: &Path, name: &str) -> Result<PathBuf> {
    sparse_ext4(
        state.join("docker-disks").join(format!("{name}.img")),
        DOCKER_DISK_BYTES,
    )
    .await
}

async fn sparse_ext4(path: PathBuf, bytes: u64) -> Result<PathBuf> {
    if path.is_file() {
        return Ok(path);
    }
    let dir = path.parent().context("missing bsdkrun disk directory")?;
    tokio::fs::create_dir_all(dir).await?;
    let image = tempfile::NamedTempFile::new_in(dir)?;
    image.as_file().set_len(bytes)?;
    let status = Command::new("mkfs.ext4")
        .args(["-q", "-F", "-m", "0"])
        .arg(image.path())
        .kill_on_drop(true)
        .status()
        .await
        .context("format bsdkrun disk with mkfs.ext4")?;
    ensure!(status.success(), "format bsdkrun disk failed");
    image.persist_noclobber(&path)?;
    Ok(path)
}

pub(crate) fn reservation(guest: &str, network: bool, cpus: u32) -> Result<u64, Error> {
    crate::check_guest_enabled(guest).map_err(Error::bad)?;
    if image(guest).is_none() {
        return Err(Error::bad("unsupported bsdkrun profile"));
    }
    if bsd(guest).is_some() {
        if std::env::var_os("UNKERNEL_BSDKRUN_PVH_LIBS").is_none()
            || !prepared_root(guest).is_some_and(|path| if guest == "openbsd-vm" {
                path.with_extension("elf").is_file() && path.with_extension("img.gz").is_file()
            } else { path.with_extension("img").is_file() })
        {
            return Err(Error::conflict(
                "the bsdkrun BSD image is still being prepared",
            ));
        }
    } else if let Some(root) = prepared_root(guest) {
        if !root.join("usr/local/libexec/unkernel-vm-init").is_file() {
            return Err(Error::conflict("the bsdkrun image is still being prepared"));
        }
    } else if guest != "alpine-vm" {
        return Err(Error::conflict(
            "this profile needs a prepared bsdkrun image",
        ));
    }
    if guest == "openbsd-vm" && cpus > 32 {
        return Err(Error::bad("OpenBSD supports up to 32 vCPUs"));
    }
    if !network {
        return Err(Error::bad(
            "bsdkrun requires guest networking for its agent",
        ));
    }
    if !(1..=u32::from(u8::MAX)).contains(&cpus) {
        return Err(Error::bad("bsdkrun requires 1 to 255 vCPUs"));
    }
    // Filesystems without reflinks copy the prepared root at first boot.
    Ok(match guest {
        "openbsd-vm" => 4 * RESERVATION,
        "arch-vm" | "fedora-vm" | "opensuse-vm" | "slackware-vm" => 3 * RESERVATION,
        "gentoo-vm" => 5 * RESERVATION,
        "nixos-vm" => 6 * RESERVATION,
        "freebsd-vm" | "netbsd-vm" => 4 * RESERVATION,
        _ => RESERVATION,
    })
}

pub(crate) fn spec(guest: &str, owner: &str, cpus: u32, memory: u32) -> Spec {
    Spec {
        command: "boot".into(),
        args: vec![
            format!("bsdkrun:{guest}"),
            owner.into(),
            cpus.to_string(),
            memory.to_string(),
        ],
        options: Default::default(),
        cwd: None,
    }
}

struct Profile<'a> {
    name: &'a str,
    image: &'static str,
    owner: &'a str,
    cpus: u32,
    memory: u32,
}

fn profile(args: &[String]) -> Option<Profile<'_>> {
    let [boot, guest, owner, cpus, memory] = args else {
        return None;
    };
    if boot != "boot"
        || owner.len() != 64
        || !owner
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    let name = guest.strip_prefix("bsdkrun:")?;
    let image = image(name)?;
    let (cpus, memory) = (cpus.parse().ok()?, memory.parse().ok()?);
    (cpus > 0 && memory > 0).then_some(Profile {
        name,
        image,
        owner,
        cpus,
        memory,
    })
}

pub(crate) fn validate(args: Vec<String>) -> Result<Option<PathBuf>, String> {
    profile(&args[1..])
        .map(|_| None)
        .ok_or_else(|| "invalid bsdkrun sandbox profile".into())
}

pub(crate) fn describe(args: Vec<String>, _: &Path) -> Option<GuestMetadata> {
    let profile = profile(&args[1..])?;
    Some(GuestMetadata {
        os: Some(bsd(profile.name).unwrap_or("Linux")),
        distro: Some(profile.name.into()),
        cpus: profile.cpus,
        memory_mib: Some(profile.memory),
        disks: vec![DiskMetadata {
            name: "root".into(),
            bytes: Some(if profile.name == "openbsd-vm" { 4 * RESERVATION } else { RESERVATION }),
        }],
    })
}

fn command() -> Command {
    let mut cmd =
        Command::new(std::env::var_os("UNKERNEL_BSDKRUN").unwrap_or_else(|| "bsdkrun".into()));
    cmd.env_remove("UNKERNEL_API_TOKEN")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}

pub(crate) async fn probe() -> Result<()> {
    let result = command()
        .arg("probe")
        .env("BSDKRUN_PROBE_ROOT_OVERLAY", "1")
        .stderr(Stdio::inherit())
        .output()
        .await
        .context("launch bsdkrun")?;
    ensure!(
        result.status.success() && result.stdout == b"bsdkrun-root-overlay-v1\n",
        "bsdkrun must provide external virtio networking and writable root overlays"
    );
    if super::volumes::enabled() {
        let supported=command().arg("probe").env("BSDKRUN_PROBE_MANAGED_DISK","1").output().await?;
        ensure!(supported.status.success() && supported.stdout==b"bsdkrun-managed-disk-v1\n","install bsdkrun with managed disk support");
    }
    Ok(())
}

struct Runtime {
    state: PathBuf,
    name: String,
    socket: PathBuf,
    agent_port: u16,
    root: Option<PathBuf>,
    root_overlay: Option<PathBuf>,
    docker_disk: Option<PathBuf>,
    bsd_disk: Option<PathBuf>,
    volumes: Vec<(String,String)>,
    mount_on_boot: Vec<(String,String)>,
    pvh_libs: Option<std::ffi::OsString>,
}

#[derive(Deserialize)]
struct Vm {
    id: String,
    name: Option<String>,
    running: bool,
}

impl Runtime {
    fn command(&self) -> Command {
        let mut cmd = command();
        cmd.env("BSDKRUN_STATE", &self.state)
            .env("BSDKRUN_EXTERNAL_NET", &self.socket)
            .env("BSDKRUN_EXTERNAL_AGENT_PORT", self.agent_port.to_string())
            .env_remove("BSDKRUN_NET_CONTROL");
        cmd.env_remove("BSDKRUN_EXTERNAL_ROOTFS");
        cmd.env_remove("BSDKRUN_EXTERNAL_BSD_DISK");
        cmd.env_remove("BSDKRUN_EXTERNAL_ROOT_OVERLAY");
        cmd.env_remove("BSDKRUN_MANAGED_DISK").env_remove("BSDKRUN_MANAGED_TOKEN");
        cmd.env("BSDKRUN_MANAGED_DISKS", serde_json::to_string(&self.volumes).expect("serializable disk list"));
        if let Some(root) = &self.root {
            cmd.env("BSDKRUN_EXTERNAL_ROOTFS", root);
        }
        if let Some(disk) = &self.bsd_disk {
            cmd.env("BSDKRUN_EXTERNAL_BSD_DISK", disk);
        }
        if let Some(disk) = &self.root_overlay {
            cmd.env("BSDKRUN_EXTERNAL_ROOT_OVERLAY", disk);
        }
        if let Some(libs) = &self.pvh_libs {
            cmd.env("LD_LIBRARY_PATH", libs);
        }
        cmd
    }

    async fn find(&self) -> Result<Option<Vm>> {
        let out = self.command()
            .env("TOKIO_WORKER_THREADS", "1")
            .args(["ps", "-a", "--json"])
            .output()
            .await?;
        ensure!(out.status.success(), "bsdkrun ps failed");
        let machines: Vec<Vm> = serde_json::from_slice(&out.stdout)?;
        Ok(machines
            .into_iter()
            .find(|vm| vm.name.as_deref() == Some(&self.name)))
    }

    async fn start_openbsd(&self, profile: &Profile<'_>, state: &Path) -> Result<tokio::process::Child> {
        use std::os::fd::AsFd;
        let template = prepared_root(profile.name).context("missing OpenBSD image directory")?;
        let kernel = template.with_extension("elf");
        let directory = self.state.join("volumes").join(&self.name);
        let disk = tokio::task::spawn_blocking(move || -> Result<PathBuf> {
            use std::io::{Read, Seek, SeekFrom, Write};
            std::fs::create_dir_all(&directory)?;
            let path = directory.join("root.img");
            if path.is_file() { return Ok(path); }
            let archive = std::fs::File::open(template.with_extension("img.gz"))?;
            let mut reader = flate2::read::GzDecoder::new(archive);
            let mut output = tempfile::NamedTempFile::new_in(&directory)?;
            let mut buffer = vec![0; 64 * 1024];
            let size = 4 * RESERVATION;
            let mut offset = 0;
            loop {
                let count = reader.read(&mut buffer)?;
                if count == 0 { break; }
                offset += count as u64;
                ensure!(offset <= size, "OpenBSD template exceeds disk size");
                if buffer[..count].iter().all(|byte| *byte == 0) {
                    output.seek(SeekFrom::Current(count as i64))?;
                } else {
                    output.write_all(&buffer[..count])?;
                }
            }
            ensure!(offset == size, "incomplete OpenBSD root image");
            output.as_file().set_len(size)?;
            output.as_file().sync_all()?;
            output.persist_noclobber(&path)?;
            std::fs::File::open(directory)?.sync_all()?;
            Ok(path)
        }).await??;
        Ok(self.command()
            .env("KRUN_PVH", "1")
            .env("BSDKRUN_STATE", state)
            .env_remove("BSDKRUN_EXTERNAL_BSD_DISK")
            .arg("kernel").arg("--kernel").arg(kernel)
            .arg("--disk").arg(disk).arg("--persist")
            .arg("--cpus").arg(profile.cpus.to_string())
            .arg("--mem").arg(profile.memory.to_string())
            .stdout(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned()?))
            .stderr(Stdio::inherit())
            .spawn()?)
    }

    async fn start(&self, profile: &Profile<'_>) -> Result<()> {
        let mut cmd = self.command();
        if let Some(vm) = self.find().await? {
            if vm.running {
                return Ok(());
            }
            cmd.args(["start", &vm.id]);
        } else if bsd(profile.name).is_some() {
            cmd.args([profile.image, "-d", "--name", &self.name, "-v", &self.name])
                .args([
                    "--cpus",
                    &profile.cpus.to_string(),
                    "--mem",
                    &profile.memory.to_string(),
                ]);
        } else {
            cmd.args(["linux", "-d", "--name", &self.name, "-v", &self.name])
                .args([
                    "--cpus",
                    &profile.cpus.to_string(),
                    "--mem",
                    &profile.memory.to_string(),
                ])
                .arg(profile.image);
            if let Some(disk) = &self.docker_disk {
                let mut mount = disk.as_os_str().to_os_string();
                mount.push(":/var/lib/docker");
                cmd.arg("--attach-disk").arg(mount);
            }
            cmd.arg("--");
            if self.root.is_some() {
                cmd.arg("/usr/local/libexec/unkernel-vm-init");
            } else {
                cmd.args(["/bin/sleep", "infinity"]);
            }
        }
        ensure!(
            cmd.stdout(Stdio::null())
                .stderr(Stdio::inherit())
                .status()
                .await?
                .success(),
            "bsdkrun boot failed"
        );
        Ok(())
    }

    async fn stop(&self) -> Result<()> {
        if let Some(vm) = self.find().await?.filter(|vm| vm.running) {
            ensure!(
                self.command()
                    .args(["stop", &vm.id])
                    .output()
                    .await?
                    .status
                    .success(),
                "bsdkrun stop failed"
            );
            for _ in 0..40 {
                if self.find().await?.is_none_or(|vm| !vm.running) {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            bail!("bsdkrun VM did not stop");
        }
        Ok(())
    }
}

/// The API's worker pipe takes precedence over the detached VM. Its closure
/// still drives a bsdkrun stop when the HTTP service exits.
pub(crate) async fn run(state: PathBuf, args: Vec<String>) -> Result<u8> {
    let profile = profile(&args).context("invalid bsdkrun worker arguments")?;
    let (network, ethernet, agent_port) = unkernel_net::vm_network().await?;
    let wire = tempfile::Builder::new()
        .prefix("uk-vm-")
        .tempdir_in("/tmp")?;
    let socket = wire.path().join("eth.sock");
    let frames = std::os::unix::net::UnixDatagram::bind(&socket)?;
    frames.set_nonblocking(true)?;
    // The socket remains nonblocking and owns the registered descriptor until
    // the bridge drops it.
    let frames = unsafe { tokio::io::unix::AsyncFd::register(frames)? };
    let name = format!("uk-{}", profile.owner);
    let is_bsd = bsd(profile.name).is_some();
    let root = prepared_root(profile.name);
    let (root, bsd_disk, pvh_libs) = if is_bsd {
        let directory = std::env::var_os("UNKERNEL_BSDKRUN_PVH_LIBS")
            .context("missing PVH libkrun library directory")?;
        let paths = std::env::var_os("LD_LIBRARY_PATH").unwrap_or_default();
        let libs = std::env::join_paths(
            std::iter::once(PathBuf::from(directory)).chain(std::env::split_paths(&paths)),
        )?;
        (
            None,
            root.map(|path| path.with_extension("img")),
            Some(libs),
        )
    } else {
        (root, None, None)
    };
    let docker_disk = if root.is_some() {
        Some(docker_disk(&state, &name).await?)
    } else {
        None
    };
    let root_overlay = if is_bsd {
        None
    } else {
        let disk = state.join("volumes").join(&name).join("root-overlay.img");
        Some(sparse_ext4(disk, ROOT_OVERLAY_BYTES).await?)
    };
    let mut runtime = Runtime {
        volumes: Vec::new(),
        mount_on_boot: Vec::new(),
        state,
        name,
        socket,
        agent_port,
        root,
        root_overlay,
        docker_disk,
        bsd_disk,
        pvh_libs,
    };
    let openbsd = profile.name == "openbsd-vm";
    if !openbsd {
        runtime.stop().await?;
    }
    let instance=std::env::var("UNKERNEL_VOLUME_INSTANCE").ok();
    if let Some(id)=&instance && super::volumes::enabled() {
        let assignments = super::volumes::call("assignments",&serde_json::json!({"instance":id}))
            .await.map_err(|e|anyhow::anyhow!(e.1))?;
        let assignments = assignments.as_array().context("invalid disk assignments")?;
        for assignment in assignments {
            let response = super::volumes::call("open",&serde_json::json!({
                "instance":id, "disk":assignment["disk"], "node":assignment["node"]
            })).await.map_err(|e|anyhow::anyhow!(e.1))?;
            if let (Some(disk), Some(fs @ ("btrfs" | "zfs" | "ufs" | "ffs"))) = (assignment["disk"].as_str(), assignment["filesystem"].as_str()) {
                runtime.mount_on_boot.push((disk.to_owned(), fs.to_owned()));
            }
            runtime.volumes.push((response["uri"].as_str().context("invalid disk URI")?.into(),
                response["token"].as_str().context("missing disk capability")?.into()));
        }
    }
    let sockets = std::env::var_os("UNKERNEL_API_CONSOLE_SOCKET")
        .context("missing worker socket directory")?;
    let ready = PathBuf::from(sockets).with_file_name("bsdkrun-agent");
    let mut link = tokio::spawn(bridge(frames, ethernet));
    let mut pipe = tokio::io::stdin();
    let mut replies = tokio::io::stdout();
    let mut clean_stop=false;
    let management = async {
        // OpenBSD uses a private persistent FFS root. Keep its VM in
        // the foreground, scoped to this worker process and its private state.
        let mut foreground = if openbsd {
            Some(runtime.start_openbsd(&profile, wire.path()).await?)
        } else {
            runtime.start(&profile).await?;
            None
        };
        let boot = async {
            if let Some(child) = foreground.as_mut() {
                tokio::select! {
                    status = child.wait() => { ensure!(status?.success(), "OpenBSD VM exited abnormally"); Ok(()) }
                    result = supervise(&runtime, &ready, profile.name) => result,
                }
            } else {
                supervise(&runtime, &ready, profile.name).await
            }
        };
        tokio::pin!(boot);
        loop {
            let op = tokio::select! {
                result = &mut boot => break result,
                op = pipe.read_u8() => match op { Ok(op) => op, Err(_) => break Ok(()) },
            };
            let len = pipe.read_u32().await? as usize;
            ensure!(len <= crate::worker::MAX_INPUT, "oversized worker request");
            pipe.read_exact(&mut vec![0; len]).await?;
            if op == b's' {
                let mut released = true;
                for (disk, fs) in &runtime.mount_on_boot {
                    if !tokio::time::timeout(Duration::from_secs(120), volume_hook(runtime.agent_port, disk, fs, "release"))
                        .await.is_ok_and(|r| r.is_ok()) {
                        released = false;
                        break;
                    }
                }
                if !released {
                    replies.write_all(b"managed volume is busy or unavailable\n").await?;
                    replies.flush().await?;
                    continue;
                }
                if openbsd {
                    // The PVH machine cannot signal ACPI poweroff. Let FFS flush
                    // and downgrade the root mount before dropping the KVM child.
                    let sealed = tokio::time::timeout(Duration::from_secs(30), async {
                        let mut agent = TcpStream::connect(("127.0.0.1", runtime.agent_port)).await?;
                        start_process(&mut agent, false, &["/bin/sh", "-ec",
                            "/bin/sync; /sbin/mount -u -f -r /"]).await?;
                        loop {
                            let (channel, data) = read_frame(&mut agent).await?;
                            if channel == 3 {
                                ensure!(data == 0u32.to_le_bytes(), "OpenBSD root is busy");
                                return Ok::<_, anyhow::Error>(());
                            }
                        }
                    }).await;
                    if !sealed.is_ok_and(|result| result.is_ok()) {
                        replies.write_all(b"OpenBSD root is busy or unavailable\n").await?;
                        replies.flush().await?;
                        continue;
                    }
                }
                clean_stop=true;
                replies.write_all(b"ok\n").await?;
                replies.flush().await?;
                break Ok(());
            }
            replies
                .write_all(b"operation unsupported by bsdkrun\n")
                .await?;
            replies.flush().await?;
        }
    };
    let result = tokio::select! {
        result = &mut link => result.map_err(anyhow::Error::from).and_then(|result| result),
        result = management => result,
    };
    let _ = std::fs::remove_file(ready);
    // Keep the network bridge running while bsdkrun syncs the attached disk
    // through the guest agent before powering off.
    let stopped = if openbsd { Ok(()) } else { runtime.stop().await };
    link.abort();
    stopped?;
    if clean_stop && result.is_ok() {
        for (_,token) in &runtime.volumes {
        super::volumes::call("release",&serde_json::json!({"instance":instance,"token":token})).await.map_err(|e|anyhow::anyhow!(e.1))?;
        }
    }
    drop(network);
    result?;
    Ok(0)
}

async fn supervise(runtime: &Runtime, ready: &Path, guest: &str) -> Result<()> {
    let mut logs = None;
    let mut ready_this_boot = false;
    let mut poll_failures = 0u32;
    loop {
        if guest != "openbsd-vm" {
            let vm = match runtime.find().await {
                Ok(Some(vm)) if vm.running => vm,
                Ok(_) => return Ok(()),
                Err(error) => {
                    poll_failures = poll_failures.saturating_add(1);
                    if poll_failures.is_power_of_two() {
                        eprintln!("VM status unavailable ({poll_failures} consecutive polls): {error}");
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
            };
            poll_failures = 0;
            if logs.is_none() {
                use std::os::fd::AsFd;
                logs = Some(
                    runtime
                        .command()
                        .args(["logs", "-f", &vm.id])
                        .stdout(Stdio::from(std::io::stderr().as_fd().try_clone_to_owned()?))
                        .stderr(Stdio::inherit())
                        .spawn()?,
                );
            }
        }
        if !ready_this_boot
            && tokio::time::timeout(
                Duration::from_secs(2),
                guest_ready(runtime.agent_port, matches!(guest, "netbsd-vm" | "openbsd-vm")),
            )
            .await
            .is_ok_and(|result| result.is_ok())
        {
            if runtime.pvh_libs.is_some() && guest != "openbsd-vm" {
                let volume = runtime.state.join("volumes").join(&runtime.name);
                tokio::fs::write(volume.join(".unkernel-booted"), b"").await?;
            }
            for (disk, fs) in &runtime.mount_on_boot {
                match tokio::time::timeout(Duration::from_secs(120), volume_hook(runtime.agent_port, disk, fs, "mount")).await {
                    Ok(Ok(())) => (),
                    Ok(Err(e)) => return Err(e.context(format!("mount managed volume {disk}"))),
                    Err(_) => bail!("managed volume {disk}: mount timed out"),
                }
            }
            let mounted: Vec<_> = runtime.mount_on_boot.iter().map(|(id, _)| id).collect();
            let mounted_file = ready.with_file_name("bsdkrun-mounted");
            let staged_mounts = mounted_file.with_extension("next");
            tokio::fs::write(&staged_mounts, serde_json::to_vec(&mounted)?).await?;
            tokio::fs::rename(staged_mounts, mounted_file).await?;
            let staged = ready.with_extension("next");
            tokio::fs::write(&staged, runtime.agent_port.to_string()).await?;
            tokio::fs::rename(staged, ready).await?;
            ready_this_boot = true;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// libkrun's vfkit wire is a Unix datagram socket. Unkernel's Ethernet
/// interface uses a four-byte big-endian length on its Unix stream.
async fn bridge(
    frames: tokio::io::unix::AsyncFd<std::os::unix::net::UnixDatagram>,
    ethernet: std::os::unix::net::UnixStream,
) -> Result<()> {
    ethernet.set_nonblocking(true)?;
    let stream = tokio::net::UnixStream::from_std(ethernet)?;
    let (mut stack_out, mut stack_in) = stream.into_split();
    let mut first = [0; 65536];
    let (n, peer) = frames
        .async_io(tokio::io::Interest::READABLE, |socket| {
            socket.recv_from(&mut first)
        })
        .await?;
    if n >= 14 {
        stack_in.write_u32(n as u32).await?;
        stack_in.write_all(&first[..n]).await?;
    }
    frames.get_ref().connect_addr(&peer)?;
    let upstream = async {
        let mut data = [0; 65536];
        loop {
            let n = frames
                .async_io(tokio::io::Interest::READABLE, |socket| {
                    socket.recv(&mut data)
                })
                .await?;
            if n >= 14 {
                stack_in.write_u32(n as u32).await?;
                stack_in.write_all(&data[..n]).await?;
            }
        }
    };
    let downstream = async {
        let mut data = [0; 65536];
        loop {
            let len = stack_out.read_u32().await? as usize;
            ensure!(
                (14..=data.len()).contains(&len),
                "invalid virtio Ethernet frame length"
            );
            stack_out.read_exact(&mut data[..len]).await?;
            frames
                .async_io(tokio::io::Interest::WRITABLE, |socket| {
                    socket.send(&data[..len])
                })
                .await?;
        }
    };
    tokio::select! { result = upstream => result, result = downstream => result }
}

async fn volume_hook(port: u16, disk: &str, filesystem: &str, operation: &str) -> Result<()> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let script = include_str!("../../../scripts/mount-managed-volume");
    start_process(&mut stream, false, &["/bin/sh", "-s", "--", disk, filesystem, operation]).await?;
    write_frame(&mut stream, 0, script.as_bytes()).await?;
    write_frame(&mut stream, 0, &[]).await?;
    loop {
        let (channel, data) = read_frame(&mut stream).await?;
        if channel == 2 {
            eprint!("{}", String::from_utf8_lossy(&data));
        } else if channel == 3 {
            ensure!(data == 0u32.to_le_bytes(), "guest mount command failed");
            return Ok(());
        }
    }
}

async fn guest_ready(port: u16, set_clock: bool) -> Result<()> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    if set_clock {
        // These PVH guests have no working time-of-day device. Set the
        // guest clock from the host before the shell can make TLS requests.
        let clock = Command::new("/bin/date")
            .args(["-u", "+%Y%m%d%H%M.%S"])
            .output()
            .await?;
        ensure!(clock.status.success(), "could not read the host clock");
        let utc = std::str::from_utf8(&clock.stdout)?.trim();
        start_process(&mut stream, false, &["/bin/date", "-u", utc]).await?;
    } else {
        start_process(&mut stream, false, &["/bin/sh", "-c", ":"]).await?;
    }
    loop {
        let (channel, data) = read_frame(&mut stream).await?;
        if channel == 3 {
            ensure!(data == 0u32.to_le_bytes(), "guest readiness command failed");
            return Ok(());
        }
    }
}

pub(crate) async fn start_process(stream: &mut TcpStream, tty: bool, args: &[&str]) -> Result<()> {
    stream.write_u8(u8::from(tty)).await?;
    stream.write_u32_le(args.len() as u32).await?;
    for arg in args {
        stream.write_u32_le(arg.len() as u32).await?;
        stream.write_all(arg.as_bytes()).await?;
    }
    stream.write_u32_le(0).await?;
    Ok(())
}

pub(crate) async fn write_frame(
    writer: &mut (impl AsyncWriteExt + Unpin),
    channel: u8,
    bytes: &[u8],
) -> Result<()> {
    writer.write_u8(channel).await?;
    writer.write_u32_le(bytes.len() as u32).await?;
    writer.write_all(bytes).await?;
    Ok(())
}

pub(crate) async fn read_frame(reader: &mut (impl AsyncReadExt + Unpin)) -> Result<(u8, Vec<u8>)> {
    let channel = reader.read_u8().await?;
    let len = reader.read_u32_le().await? as usize;
    ensure!(len <= 65536, "oversized bsdkrun agent frame");
    let mut data = vec![0; len];
    reader.read_exact(&mut data).await?;
    Ok((channel, data))
}

pub(crate) enum Session {
    Shell(crate::terminals::Size),
    Tcp(u16),
    Rex(bool),
    Herdr(Vec<String>),
}

pub(crate) async fn relay(
    web: &mut WebSocket,
    mut stream: TcpStream,
    session: Session,
    os: Option<&str>,
) -> Result<()> {
    let raw = !matches!(session, Session::Shell(_));
    let rex = matches!(session, Session::Rex(_));
    let herdr = matches!(session, Session::Herdr(_));
    match session {
        Session::Shell(size) if os == Some("OpenBSD") => {
            // Use the native shell and its login configuration.
            start_process(&mut stream, true, &["/bin/sh", "-c",
                "export HOME=/root PATH=/usr/local/bin:/usr/local/sbin:/bin:/sbin:/usr/bin:/usr/sbin; cd /root || exit; exec /usr/local/bin/zsh -il"]).await?;
            resize(&mut stream, size).await?;
        }
        Session::Shell(size) => {
            let setup = if matches!(os, Some("FreeBSD" | "NetBSD")) {
                "export HOME=/root TERM=\"${TERM:-xterm}\"; cd \"$HOME\" || exit;"
            } else {
                "if [ ! -r /etc/profile.d/unkernel-neofetch.sh ] && command -v neofetch >/dev/null 2>&1; then neofetch; fi;"
            };
            let shell = format!(
                "export PATH=/usr/local/bin:/usr/local/sbin:/usr/pkg/bin:/usr/pkg/sbin:/usr/bin:/bin:/usr/sbin:/sbin; \
                 {setup} if command -v bash >/dev/null 2>&1; then exec bash -il; fi; exec sh -il"
            );
            start_process(&mut stream, true, &["/bin/sh", "-c", &shell]).await?;
            resize(&mut stream, size).await?;
        }
        Session::Tcp(port) => {
            let port = port.to_string();
            let dial = if matches!(os, Some("FreeBSD" | "NetBSD" | "OpenBSD")) {
                "exec /usr/bin/nc 127.0.0.1 \"$1\""
            } else {
                "exec busybox nc 127.0.0.1 \"$1\""
            };
            start_process(&mut stream, false, &["/bin/sh", "-c", dial, "nc", &port]).await?;
        }
        Session::Rex(dial) => {
            let operation = if dial {
                "dial-stdio"
            } else {
                "autostart-status"
            };
            let mut args = vec!["/usr/bin/env"];
            if os == Some("FreeBSD") {
                args.extend(["HOME=/root", "REX_RUNTIME_DIR=/var/run/rex"]);
            } else {
                args.push("REX_RUNTIME_DIR=/run/rex");
            }
            args.extend([
                "/usr/local/bin/rex",
                "--timeout",
                "120s",
                "__internal",
                operation,
            ]);
            start_process(&mut stream, false, &args).await?;
        }
        Session::Herdr(args) => {
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            start_process(&mut stream, false, &args).await?;
        }
    }
    if raw && !herdr {
        web.send(Message::Text("ready".into())).await?;
    }
    let (mut read, mut write) = stream.into_split();
    let (mut output, mut input) = web.split();
    let upstream = async {
        while let Some(msg) = input.next().await {
            match msg? {
                Message::Binary(data) if !data.is_empty() => {
                    write_frame(&mut write, 0, &data).await?
                }
                Message::Text(text) if raw && text == "eof" => {
                    write_frame(&mut write, 0, &[]).await?
                }
                Message::Text(text) if !raw => {
                    resize(&mut write, serde_json::from_str(&text)?).await?
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
        Ok(())
    };
    let downstream = async {
        loop {
            match read_frame(&mut read).await? {
                (channel @ (1 | 2), data) if herdr => {
                    let mut frame = Vec::with_capacity(data.len() + 1);
                    frame.push(channel - 1);
                    frame.extend(data);
                    output.send(Message::Binary(frame.into())).await?;
                }
                (2, data) if rex => {
                    output
                        .send(Message::Text(
                            format!("stderr:{}", String::from_utf8_lossy(&data)).into(),
                        ))
                        .await?;
                }
                (2, _) if raw => {}
                (1 | 2, data) => output.send(Message::Binary(data.into())).await?,
                (3, status) => {
                    if rex || herdr {
                        let code = u32::from_le_bytes(
                            status
                                .try_into()
                                .map_err(|_| anyhow::anyhow!("invalid guest exit status"))?,
                        );
                        output
                            .send(Message::Text(format!("exit:{code}").into()))
                            .await?;
                    } else if raw {
                        output.send(Message::Text("eof".into())).await?;
                    }
                    return Ok(());
                }
                _ => bail!("unexpected bsdkrun agent frame"),
            }
        }
    };
    tokio::select! { result = upstream => result, result = downstream => result }
}

async fn resize(
    writer: &mut (impl AsyncWriteExt + Unpin),
    size: crate::terminals::Size,
) -> Result<()> {
    ensure!(size.rows > 0 && size.cols > 0, "invalid terminal size");
    let rows = size.rows.to_le_bytes();
    let cols = size.cols.to_le_bytes();
    write_frame(writer, 4, &[rows[0], rows[1], cols[0], cols[1]]).await
}
