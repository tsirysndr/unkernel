// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use crate::{Run, network::Backend, prepare};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};
use wasmparser::{Parser, Payload};

#[derive(clap::Args)]
pub struct Boot {
    #[command(flatten)]
    session: crate::SessionOptions,
    /// Original or Wasmtime-prepared unkernel kernel.
    kernel: PathBuf,
    /// Guest root disk image.
    rootfs: PathBuf,
    #[arg(long, default_value_t=1, value_parser=clap::value_parser!(u32).range(1..=256))]
    cpus: u32,
    /// Guest RAM in MiB (defaults to the OS boot profile).
    #[arg(long)]
    mem: Option<u32>,
    /// Network backend (defaults to gvproxy).
    #[arg(long, value_enum, conflicts_with = "tailnet")]
    net: Option<Backend>,
    /// Compile hot AArch64 regions.
    #[arg(long)]
    jit: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Os {
    Linux,
    Freebsd,
    Netbsd,
    Openbsd,
    Xnu,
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

pub fn prepare_for_boot(path: PathBuf) -> Result<PathBuf> {
    let bytes = fs::read(&path).with_context(|| format!("read kernel {}", path.display()))?;
    if inspect(&bytes)?.prepared {
        Ok(path)
    } else {
        prepared(&path, &bytes)
    }
}

fn prepared(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let dir = Path::new("vendor/build/native/prepared-v1");
    fs::create_dir_all(dir)?;
    let output = dir.join(format!("{:x}.wasm", Sha256::digest(bytes)));
    if !output.is_file() {
        eprintln!("Preparing {} for Wasmtime", path.display());
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(&prepare::prepare(path)?)?;
        temp.persist(&output)?;
    }
    Ok(output)
}

// The base initramfs locates distro overlays by filesystem label. Other
// whole-disk roots boot directly, as in the Node CLI's --disk path.
fn distro_image(path: &Path) -> Result<bool> {
    let mut sb = [0; 136];
    let n = fs::File::open(path)?.read_at(&mut sb, 1024)?;
    let label = b"kwroot\0";
    Ok(
        (n >= 80 && sb[..4] == [0xe2, 0xe1, 0xf5, 0xe0] && sb[64..].starts_with(label))
            || (n >= 136 && sb[56..58] == [0x53, 0xef] && sb[120..].starts_with(label)),
    )
}

impl Boot {
    pub fn resolve(self) -> Result<Run> {
        ensure!(
            self.rootfs.is_file(),
            "missing root disk {}",
            self.rootfs.display()
        );
        let mut kernel = self.kernel;
        let read = |p: &Path| fs::read(p).with_context(|| format!("read kernel {}", p.display()));
        let mut bytes = read(&kernel)?;
        let mut info = inspect(&bytes)?;
        if self.cpus > 1 && !info.shared {
            let parent = kernel.parent().unwrap_or(Path::new("."));
            let mp = match info.os {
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
            self.rootfs
                .to_str()
                .context("root disk path must be UTF-8")?
                .to_owned(),
        ];
        let mut initrd = None;
        let direct_root = info.os == Os::Linux && !distro_image(&self.rootfs)?;
        let (mem, append) = match info.os {
            Os::Linux if direct_root => (256, Some("console=hvc0 root=/dev/wda rw".into())),
            Os::Linux => {
                disk[0].push_str(":ro");
                if !info.initrd {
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
                (256, Some("console=hvc0 rdinit=/init".into()))
            }
            Os::Netbsd => (256, Some("root=ld0a".into())),
            Os::Freebsd => (1024, Some("vfs.root.mountfrom=ufs:/dev/kwblk0".into())),
            Os::Openbsd => (1024, None),
            Os::Xnu => {
                let mut args = String::from("fips_mode=64");
                let mut sidecar = self.rootfs.as_os_str().to_owned();
                sidecar.push(".uuid");
                let kexts = self.rootfs.with_file_name("kexts.kwkc");
                // APFS containers have NXSB in the first object header.
                let mut header = [0; 36];
                use std::io::Read;
                fs::File::open(&self.rootfs)?.read_exact(&mut header)?;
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
                (2048, Some(args))
            }
        };
        if !info.prepared {
            kernel = prepared(&kernel, &bytes)?;
        }
        let net = self.net.unwrap_or(if self.session.net_mtu.is_some() {
            Backend::User
        } else {
            Backend::Gvproxy
        });
        Ok(Run {
            session: self.session,
            kernel,
            disk,
            initrd,
            skip_embedded_initrd: direct_root,
            append,
            mem: self.mem.unwrap_or(mem),
            cpus: self.cpus,
            jit: self.jit,
            no_jit: false,
            net: Some(net),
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
                session: Default::default(),
                kernel: kernel.clone(),
                rootfs: disk.clone(),
                cpus: 1,
                mem: None,
                net: None,
                jit: false,
            }
            .resolve()?;
            assert_eq!(run.net, Some(Backend::Gvproxy));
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
