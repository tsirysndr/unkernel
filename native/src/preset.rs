// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Run, network::Backend, prepare};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use wasmparser::{Parser, Payload};

#[derive(clap::Args)]
pub struct Boot {
    #[command(flatten)]
    pub(crate) session: crate::SessionOptions,
    /// Original or Wasmtime-prepared unkernel kernel.
    kernel: Option<PathBuf>,
    /// Guest root disk image.
    rootfs: Option<PathBuf>,
    /// Seed a private writable BSD or XNU root disk from the base image on first boot.
    #[arg(long, requires = "persist_disks")]
    private_root_copy: Option<PathBuf>,
    /// Boot a named OS using the project build artifacts.
    #[arg(long, value_enum)]
    os: Option<Os>,
    /// Select a locally built Linux distribution.
    #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(unkernel_api::LINUX_DISTROS.iter().copied().chain(["none"])), conflicts_with = "rootfs")]
    distro: Option<String>,
    /// Select the Linux console user.
    #[arg(long)]
    user: Option<String>,
    #[arg(long, env="UNKERNEL_GUEST_CPUS", default_value_t=1, value_parser=clap::value_parser!(u32).range(1..=256))]
    cpus: u32,
    /// Guest RAM in MiB (defaults to the OS boot profile).
    #[arg(long)]
    mem: Option<u32>,
    /// Network backend (defaults to in-process user networking).
    #[arg(long, value_enum, conflicts_with = "tailnet")]
    net: Option<Backend>,
    /// Compile hot AArch64 regions.
    #[arg(long)]
    jit: bool,
}

#[derive(Clone, Copy, PartialEq, Debug, clap::ValueEnum)]
enum Os {
    Linux,
    Freebsd,
    Netbsd,
    Openbsd,
    Zircon,
    Xnu,
}

impl Os {
    fn memory(self) -> u32 {
        match self {
            Os::Linux | Os::Netbsd => 256,
            Os::Freebsd | Os::Openbsd => 1024,
            Os::Zircon => 1920,
            Os::Xnu => 2048,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Os::Linux => "Linux",
            Os::Netbsd => "NetBSD",
            Os::Freebsd => "FreeBSD",
            Os::Openbsd => "OpenBSD",
            Os::Zircon => "Zircon",
            Os::Xnu => "XNU",
        }
    }

    fn root_disk(self, build: &Path, distro: Option<&str>) -> PathBuf {
        match self {
            Os::Linux => {
                let name = distro.unwrap_or("alpine");
                let dir = build.join("distro");
                let erofs = dir.join(format!("{name}.erofs"));
                let ext4 = dir.join(format!("{name}.ext4"));
                if !erofs.exists() && ext4.is_file() {
                    ext4
                } else {
                    erofs
                }
            }
            Os::Zircon => build.join("zircon/debian.zbi"),
            Os::Xnu => build.join("xnu/root-apfs.img"),
            os => {
                let name = format!("{os:?}").to_lowercase();
                build.join(&name).join(format!("{name}.img"))
            }
        }
    }
}

struct Info {
    os: Os,
    prepared: bool,
    initrd: bool,
    shared: bool,
}

fn inspect(bytes: &[u8]) -> Result<Info> {
    let mut prepared = false;
    let mut initrd = false;
    let mut shared = false;
    let mut os = None;
    for item in Parser::new(0).parse_all(bytes) {
        match item? {
            Payload::CustomSection(s) if s.name() == "unkernel.initrd" => {
                initrd = !s.data().is_empty()
            }
            Payload::ImportSection(s) => {
                for i in s.into_imports() {
                    let i = i?;
                    if let wasmparser::TypeRef::Memory(m) = i.ty
                        && i.module == "env"
                        && i.name == "memory"
                    {
                        shared = m.shared;
                    }
                }
            }
            Payload::ExportSection(s) => {
                for exp in s {
                    match exp?.name {
                        prepare::STACK_MEMORY => prepared = true,
                        "linux_banner" => os = Some(Os::Linux),
                        _ => {}
                    }
                }
            }
            Payload::DataSection(s) if os.is_none() => {
                for seg in s {
                    os = seg?.data.split(|&b| b == 0 || b == b'\n').find_map(banner);
                    if os.is_some() {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Info {
        os: os.context("unrecognized kernel release banner; use run for a custom kernel")?,
        initrd,
        shared,
        prepared,
    })
}

// Release banners survive stripping and renaming project kernels.
fn banner(line: &[u8]) -> Option<Os> {
    if line == b"ZIRCON KERNEL OOPS" {
        return Some(Os::Zircon);
    }
    if line.starts_with(b"Darwin Kernel Version ") {
        return Some(Os::Xnu);
    }
    if line.starts_with(b"Linux version ") {
        return Some(Os::Linux);
    }
    for (prefix, kind) in [
        (b"NetBSD ".as_slice(), Os::Netbsd),
        (b"FreeBSD ", Os::Freebsd),
        (b"OpenBSD ", Os::Openbsd),
    ] {
        if line.strip_prefix(prefix).is_some_and(|r| {
            r.first().is_some_and(u8::is_ascii_digit) && r.windows(2).any(|w| w == b" #")
        }) {
            return Some(kind);
        }
    }
    None
}

pub fn precompile_for_boot(path: PathBuf) -> Result<()> {
    let bytes = fs::read(&path).with_context(|| format!("read kernel {}", path.display()))?;
    let info = inspect(&bytes)?;
    let regular = if info.prepared {
        path.clone()
    } else {
        cached_prepare(&path, &bytes, false)?
    };
    eprintln!("Compiling or loading cached native code for {}...", regular.display());
    unkernel_runtime::load_kernel(regular)?;
    if !info.prepared && info.shared && matches!(info.os, Os::Freebsd | Os::Netbsd | Os::Openbsd | Os::Xnu) {
        let checkpoint = cached_prepare(&path, &bytes, true)?;
        eprintln!("Precompiling the SMP checkpoint kernel...");
        unkernel_runtime::load_for_session(checkpoint, true)?;
    }
    Ok(())
}

fn cached_prepare(path: &Path, bytes: &[u8], smp_checkpoint: bool) -> Result<PathBuf> {
    let dir = Path::new(if smp_checkpoint {
        "vendor/build/native/checkpoint-smp-v2"
    } else {
        "vendor/build/native/prepared-v1"
    });
    fs::create_dir_all(dir)?;
    let output = dir.join(format!("{:x}.wasm", Sha256::digest(bytes)));
    if !output.is_file() {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(output.with_extension("lock"))?;
        lock.lock()?;
        if output.is_file() {
            return Ok(output);
        }
        eprintln!("Preparing {} for Wasmtime", path.display());
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&if smp_checkpoint {
            prepare::prepare_smp(path)?
        } else {
            prepare::prepare(path)?
        })?;
        temp.persist(&output)?;
    }
    Ok(output)
}

// The base initramfs locates distro overlays by filesystem label. Other
// whole-disk roots boot directly, as in the Node CLI's --disk path.
fn distro_image(path: &Path) -> Result<bool> {
    let mut sb = [0; 136];
    let disk = unkernel_disk::Disk::open(path, true, false)?;
    let n = disk.size().saturating_sub(1024).min(sb.len() as u64) as usize;
    if n > 0 {
        disk.read(&mut sb[..n], 1024)?;
    }
    let label = b"kwroot\0";
    Ok(
        (n >= 80 && sb[..4] == [0xe2, 0xe1, 0xf5, 0xe0] && sb[64..].starts_with(label))
            || (n >= 136 && sb[56..58] == [0x53, 0xef] && sb[120..].starts_with(label)),
    )
}

// Inspect definitions once when loaded or changed. Never fetch remote images or
// prepare a kernel just to render the inventory.
pub fn describe(argv: Vec<String>, cwd: &Path) -> Option<unkernel_api::GuestMetadata> {
    use clap::Parser as _;
    use unkernel_api::{DiskMetadata, GuestMetadata};
    let kernel_os = |kernel: &Path| -> Option<Os> {
        let path = cwd.join(kernel);
        let metadata = fs::metadata(&path).ok()?;
        if !metadata.is_file() || metadata.len() > 128 << 20 {
            return None;
        }
        inspect(&fs::read(path).ok()?).ok().map(|info| info.os)
    };
    let disk = |path: &Path| {
        let remote = unkernel_disk::is_url(path) || unkernel_disk::is_remote_disk(path);
        let raw = path.to_string_lossy();
        let name = if remote {
            let url = raw.split(['?', '#']).next().unwrap_or("");
            url.split_once("://")
                .and_then(|(_, rest)| rest.split_once('/'))
                .and_then(|(_, path)| path.rsplit('/').next())
                .filter(|name| !name.is_empty())
                .unwrap_or("Remote image")
        } else {
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Disk image")
        };
        DiskMetadata {
            name: name.to_owned(),
            bytes: if remote {
                None
            } else {
                fs::metadata(cwd.join(path))
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
            },
        }
    };
    match crate::Cli::try_parse_from(argv).ok()?.command {
        crate::Command::Boot(b) => {
            let os = b.os.or_else(|| match &b.kernel {
                Some(k) => kernel_os(k),
                None => Some(Os::Linux),
            });
            let distro = if os == Some(Os::Linux) && b.rootfs.is_none() {
                Some(b.distro.as_deref().unwrap_or("alpine"))
                    .filter(|d| *d != "none")
                    .map(str::to_owned)
            } else {
                None
            };
            let mut disks = Vec::new();
            if b.distro.as_deref() != Some("none") {
                let root = b.rootfs.or_else(|| {
                    os.map(|os| os.root_disk(&cwd.join("vendor/build"), b.distro.as_deref()))
                });
                if let Some(path) = root {
                    disks.push(disk(&path));
                    if os == Some(Os::Xnu) && cwd.join(path.with_file_name("kexts.kwkc")).is_file()
                    {
                        disks.push(disk(&path.with_file_name("kexts.kwkc")));
                    }
                } else {
                    disks.push(DiskMetadata {
                        name: "OS default".into(),
                        bytes: None,
                    });
                }
            }
            disks.extend(b.session.data.as_deref().map(disk));
            Some(GuestMetadata {
                os: os.map(Os::name),
                distro,
                cpus: b.cpus,
                memory_mib: b.mem.or_else(|| os.map(Os::memory)),
                disks,
            })
        }
        crate::Command::Run(r) => {
            let disks = r
                .disk
                .iter()
                .map(|p| disk(Path::new(p.strip_suffix(":ro").unwrap_or(p))))
                .chain(r.session.data.as_deref().map(disk))
                .collect();
            Some(GuestMetadata {
                os: kernel_os(&r.kernel).map(Os::name),
                distro: None,
                cpus: r.cpus,
                memory_mib: Some(r.mem),
                disks,
            })
        }
        _ => None,
    }
}

impl Boot {
    pub(crate) fn check_profile(&self) -> Result<(), String> {
        if let Some(os) = self.os {
            unkernel_api::check_guest_enabled(os.name())?;
        }
        if let Some(distro) = &self.distro {
            unkernel_api::check_guest_enabled(distro)?;
        }
        Ok(())
    }

    pub fn resolve(self) -> Result<Run> {
        self.check_profile().map_err(anyhow::Error::msg)?;
        let build = Path::new("vendor/build");
        let requested = self.os.unwrap_or(Os::Linux);
        let kernel_name = |os| match os {
            Os::Zircon => "zircon/zircon.wasm",
            Os::Linux => "bundle/unkernel.wasm",
            Os::Netbsd => "netbsd/netbsd32.wasm",
            Os::Freebsd => "freebsd/freebsd32.wasm",
            Os::Openbsd => "openbsd/openbsd32.wasm",
            Os::Xnu => "xnu/obj/RELEASE_ARM64_WASM/kernel.wasm",
        };
        let local_first = Path::new("kernel/build.sh").is_file()
            && std::env::var_os("UNKERNEL_RELEASE_URL").is_none();
        let mut kernel = if let Some(path) = self.kernel {
            crate::assets::local(path)?
        } else {
            let path = build.join(kernel_name(requested));
            if path.is_file() || local_first {
                path
            } else {
                let name = match requested {
                    Os::Linux => "unkernel.wasm".into(),
                    os => format!("{os:?}{}.wasm", if self.cpus > 1 { "-mp" } else { "" })
                        .to_lowercase(),
                };
                if requested == Os::Zircon {
                    crate::assets::zircon(&name)?
                } else {
                    crate::assets::local(crate::assets::release(&name)?.into())?
                }
            }
        };
        let read = |p: &Path| fs::read(p).with_context(|| format!("read kernel {}", p.display()));
        let mut bytes = read(&kernel)?;
        let mut info = inspect(&bytes)?;
        unkernel_api::check_guest_enabled(info.os.name()).map_err(anyhow::Error::msg)?;
        if info.os == Os::Linux {
            unkernel_api::check_guest_enabled(self.distro.as_deref().unwrap_or("alpine"))
                .map_err(anyhow::Error::msg)?;
        }
        ensure!(
            self.os.is_none_or(|os| os == info.os),
            "--os does not match the kernel"
        );
        ensure!(
            info.os == Os::Linux || (self.distro.is_none() && self.user.is_none()),
            "--distro and --user require Linux"
        );
        let base_only = self.distro.as_deref() == Some("none");
        let explicit_disk = self.rootfs.is_some();
        let mut rootfs = self
            .rootfs
            .unwrap_or_else(|| info.os.root_disk(build, self.distro.as_deref()));
        if !base_only && !explicit_disk && !local_first && !rootfs.is_file() {
            rootfs = match info.os {
                Os::Linux => crate::assets::distro(self.distro.as_deref().unwrap_or("alpine"))?,
                Os::Zircon => crate::assets::zircon("debian.zbi")?,
                Os::Xnu => anyhow::bail!("XNU needs your local macOS root image"),
                os => crate::assets::image(&format!("{os:?}").to_lowercase())?,
            };
        }
        ensure!(
            base_only
                || rootfs.is_file()
                || unkernel_disk::is_url(&rootfs)
                || unkernel_disk::is_remote_disk(&rootfs),
            "missing root disk {}",
            rootfs.display()
        );
        if self.cpus > 1 && !info.shared {
            let parent = kernel.parent().unwrap_or(Path::new("."));
            let mp = match info.os {
                Os::Zircon => parent.join("zircon-smp.wasm"),
                Os::Linux => parent.join("../kernel-smp/vmlinux32.wasm"),
                Os::Xnu => parent.join("../../obj-smp/RELEASE_ARM64_WASM/kernel.wasm"),
                os => {
                    let name = format!("{os:?}").to_lowercase();
                    parent.join(format!("{name}-mp32.wasm"))
                }
            };
            ensure!(
                mp.is_file(),
                "--cpus {} requires an SMP kernel; supply its Wasm file",
                self.cpus
            );
            bytes = read(&mp)?;
            let mp_info = inspect(&bytes)?;
            ensure!(
                mp_info.shared && mp_info.os == info.os,
                "invalid SMP kernel {}",
                mp.display()
            );
            eprintln!("Using SMP kernel {}", mp.display());
            info = mp_info;
            kernel = mp;
        }
        let mut disk = vec![
            rootfs
                .to_str()
                .context("root disk path must be UTF-8")?
                .to_owned(),
        ];
        let mut initrd = None;
        if base_only {
            disk.clear();
        }
        let direct_root = info.os == Os::Linux && !base_only && !distro_image(&rootfs)?;
        ensure!(
            !direct_root || self.distro.is_none(),
            "named Linux distro requires a disk labeled kwroot"
        );
        let mut append = match info.os {
            Os::Linux if direct_root => Some("console=hvc0 root=/dev/wda rw".into()),
            Os::Linux => {
                if let Some(image) = disk.first_mut() {
                    image.push_str(":ro");
                }
                if let Some(path) = std::env::var_os("UNKERNEL_LINUX_INITRD") {
                    let path = PathBuf::from(path);
                    ensure!(path.is_file(), "missing Linux initramfs {}", path.display());
                    initrd = Some(path);
                } else if !info.initrd {
                    let sibling = kernel
                        .parent()
                        .unwrap_or(Path::new("."))
                        .join("../initramfs/base.cpio");
                    let p = if sibling.is_file() {
                        sibling
                    } else {
                        PathBuf::from("vendor/build/initramfs/base.cpio")
                    };
                    ensure!(
                        p.is_file(),
                        "Linux needs a bundled initramfs or {}",
                        p.display()
                    );
                    initrd = Some(p);
                }
                Some("console=hvc0 rdinit=/init".into())
            }
            Os::Netbsd => Some("root=ld0a".into()),
            Os::Freebsd => Some("vfs.root.mountfrom=ufs:/dev/kwblk0".into()),
            Os::Zircon | Os::Openbsd => None,
            Os::Xnu => {
                let mut args = String::from("fips_mode=64");
                let mut sidecar = rootfs.as_os_str().to_owned();
                sidecar.push(".uuid");
                let kexts = rootfs.with_file_name("kexts.kwkc");
                // APFS containers have NXSB in the first object header.
                let mut header = [0; 36];
                use std::io::Read;
                fs::File::open(&rootfs)?.read_exact(&mut header)?;
                let apfs = &header[32..] == b"NXSB" || Path::new(&sidecar).exists();
                if apfs {
                    let id = fs::read_to_string(&sidecar).with_context(|| {
                        format!("read APFS volume UUID {}", Path::new(&sidecar).display())
                    })?;
                    ensure!(
                        id.split_whitespace().count() == 1,
                        "invalid APFS volume UUID"
                    );
                    args.push_str(&format!(" rd=uuid boot-uuid={}", id.trim()));
                    ensure!(kexts.is_file(), "APFS requires {}", kexts.display());
                }
                if kexts.is_file() {
                    disk.push(format!("{}:ro", kexts.display()));
                }
                if self.cpus > 1 {
                    args.push_str(" cpu_boot_timeout_secs=60");
                }
                Some(args)
            }
        };
        if let Some(copy) = self.private_root_copy {
            ensure!(
                info.os != Os::Linux,
                "Linux distributions use --data for their private disk"
            );
            if !copy.try_exists()? {
                let parent = copy
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let temp = tempfile::NamedTempFile::new_in(parent)?;
                fs::copy(&rootfs, temp.path())?;
                temp.as_file().set_permissions(
                    <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o600),
                )?;
                temp.as_file().sync_all()?;
                match temp.persist_noclobber(&copy) {
                    Ok(_) => {}
                    Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.into()),
                }
            }
            disk[0] = copy
                .to_str()
                .context("private root path must be UTF-8")?
                .into();
        }
        if info.os == Os::Zircon {
            initrd = disk.pop().map(PathBuf::from);
        }
        if let Some(user) = self.user {
            ensure!(
                !user.is_empty()
                    && user.len() <= 64
                    && user
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-._".contains(&c)),
                "invalid guest user name"
            );
            append
                .get_or_insert_with(String::new)
                .push_str(&format!(" kw.user={user}"));
        }
        if !info.prepared {
            kernel = cached_prepare(
                &kernel,
                &bytes,
                info.shared
                    && info.os != Os::Linux
                    && (self.session.branchable
                        || self.session.save.is_some()
                        || self.session.restore.is_some()),
            )?;
        }
        Ok(Run {
            session: self.session,
            kernel,
            disk,
            initrd,
            skip_embedded_initrd: direct_root,
            append,
            mem: self.mem.unwrap_or_else(|| info.os.memory()),
            cpus: self.cpus,
            jit: self.jit,
            no_jit: false,
            net: self.net,
            net_socket: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wasm_encoder::{ConstExpr, CustomSection, DataSection, ExportKind, ExportSection, Module};

    #[test]
    fn boot_profiles_follow_the_kernel_contents() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let kernel = dir.path().join("kernel.wasm");
        let disk = dir.path().join("root.img");
        let mut image = vec![0; 1536];
        image[1024..1028].copy_from_slice(&[0xe2, 0xe1, 0xf5, 0xe0]);
        image[1088..1094].copy_from_slice(b"kwroot");
        fs::write(&disk, image)?;
        fs::write(
            dir.path().join("root.img.uuid"),
            "41094170-FFB1-45D4-90A8-0526203B44E2\n",
        )?;
        fs::write(dir.path().join("kexts.kwkc"), [])?;
        for (banner, mem, args) in [
            ("Linux version 7.3", 256, Some("console=hvc0 rdinit=/init")),
            ("NetBSD 11.99 (GENERIC) #0", 256, Some("root=ld0a")),
            (
                "FreeBSD 16.0-CURRENT #2",
                1024,
                Some("vfs.root.mountfrom=ufs:/dev/kwblk0"),
            ),
            ("OpenBSD 8.0-current (GENERIC) #4", 1024, None),
            (
                "Darwin Kernel Version 24.6",
                2048,
                Some("fips_mode=64 rd=uuid boot-uuid=41094170-FFB1-45D4-90A8-0526203B44E2"),
            ),
        ] {
            let mut module = Module::new();
            let mut exports = ExportSection::new();
            exports.export(prepare::STACK_MEMORY, ExportKind::Memory, 1);
            module.section(&exports);
            let mut data = DataSection::new();
            data.active(0, &ConstExpr::i32_const(0), banner.bytes());
            module.section(&data);
            module.section(&CustomSection {
                name: "unkernel.initrd".into(),
                data: (&b"cpio"[..]).into(),
            });
            fs::write(&kernel, module.finish())?;
            let run = Boot {
                private_root_copy: None,
                session: Default::default(),
                kernel: Some(kernel.clone()),
                rootfs: Some(disk.clone()),
                os: None,
                distro: None,
                user: None,
                cpus: 1,
                mem: None,
                net: None,
                jit: false,
            }
            .resolve()?;
            assert_eq!(run.net, None);
            assert_eq!((run.mem, run.append.as_deref()), (mem, args));
            assert_eq!(run.disk[0].ends_with(":ro"), banner.starts_with("Linux"));
            assert_eq!(
                run.disk.len(),
                if banner.starts_with("Darwin") { 2 } else { 1 }
            );
        }
        Ok(())
    }
}

#[test]
#[ignore = "requires local UP and SMP build artifacts for all five kernels"]
fn verify_local_kernel_signatures() -> Result<()> {
    for (path, os, smp) in [
        ("bundle/unkernel.wasm", Os::Linux, false),
        ("kernel-smp/vmlinux32.wasm", Os::Linux, true),
        ("netbsd/netbsd32.wasm", Os::Netbsd, false),
        ("netbsd/netbsd-mp32.wasm", Os::Netbsd, true),
        ("freebsd/freebsd32.wasm", Os::Freebsd, false),
        ("freebsd/freebsd-mp32.wasm", Os::Freebsd, true),
        ("openbsd/openbsd32.wasm", Os::Openbsd, false),
        ("openbsd/openbsd-mp32.wasm", Os::Openbsd, true),
        ("xnu/obj/RELEASE_ARM64_WASM/kernel.wasm", Os::Xnu, false),
        ("xnu/obj-smp/RELEASE_ARM64_WASM/kernel.wasm", Os::Xnu, true),
    ] {
        let info = inspect(&fs::read(Path::new("../vendor/build").join(path))?)?;
        assert_eq!((info.os, info.shared), (os, smp), "{path}");
    }
    Ok(())
}
