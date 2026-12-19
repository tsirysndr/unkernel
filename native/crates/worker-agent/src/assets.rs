// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use super::*;
use sha2::{Digest, Sha256};
use std::io::Seek;
use tempfile::NamedTempFile;

const RELEASES: &str = "https://github.com/tsirysndr/unkernel-assets/releases";
const BOOT: &[&str] = &[
    "bundle/unkernel.wasm",
    "kernel-smp/vmlinux32.wasm",
    "initramfs/base.cpio",
    "disk/kwdata.kwsparse.gz",
];

fn checksum(base: &str, manifest: &str, name: &str) -> Result<String> {
    let text = output(Command::new("curl").args([
        "-fsSL",
        "--retry",
        "3",
        &format!("{base}/{manifest}"),
    ]))?;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if let (Some(hash), Some(path)) = (fields.next(), fields.next())
            && path.trim_start_matches("./") == name
            && hash.len() == 64
        {
            return Ok(hash.into());
        }
    }
    bail!("Missing checksum for {name}")
}
fn download(url: &str, hash: &str, tmp: &Path) -> Result<NamedTempFile> {
    eprintln!("Downloading {}", url.rsplit('/').next().unwrap_or(url));
    let mut f = NamedTempFile::new_in(tmp)?;
    checked(
        Command::new("curl")
            .args([
                "--fail",
                "--silent",
                "--show-error",
                "--location",
                "--retry",
                "3",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "-o",
            ])
            .arg(f.path())
            .arg(url),
    )?;
    let mut digest = Sha256::new();
    std::io::copy(f.as_file_mut(), &mut digest)?;
    ensure!(
        hex::encode(digest.finalize()) == hash,
        "Checksum mismatch for {url}"
    );
    f.as_file_mut().rewind()?;
    Ok(f)
}
fn extract(archive: &Path, member: &str, dest: &Path, mode: u32, zip: bool) -> Result<()> {
    let dir = dest.parent().unwrap();
    fs::create_dir_all(dir)?;
    let out = NamedTempFile::new_in(dir)?;
    let mut cmd = if zip {
        let mut c = Command::new("unzip");
        c.arg("-p");
        c
    } else {
        let mut c = Command::new("tar");
        c.arg("-xzOf");
        c
    };
    checked(cmd.arg(archive).arg(member).stdout(out.reopen()?))?;
    ensure!(
        out.as_file().metadata()?.len() > 0,
        "Archive member {member} is empty"
    );
    out.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    out.persist(dest)?;
    Ok(())
}
fn tool(
    base: &str,
    name: &str,
    platform: &str,
    arch: &str,
    bin: &Path,
    state: &Path,
) -> Result<()> {
    let asset = format!("{name}-{platform}-{arch}.tar.gz");
    let manifest = if name == "unkernel" && platform != "linux-musl" {
        "SHA256SUMS".to_owned()
    } else {
        format!("{asset}.sha256")
    };
    let archive = download(
        &format!("{base}/{asset}"),
        &checksum(base, &manifest, &asset)?,
        state,
    )?;
    extract(
        archive.path(),
        if name == "workerd-unkernel" {
            "./workerd"
        } else {
            name
        },
        &bin.join(if name == "workerd-unkernel" {
            "workerd"
        } else {
            name
        }),
        0o755,
        false,
    )
}
fn packages(names: &[&str]) -> Result<()> {
    let (pm, args) = if which("apk").is_some() {
        ("apk", vec!["add", "--no-cache"])
    } else if which("apt-get").is_some() {
        admin("apt-get", &["update"])?;
        ("apt-get", vec!["install", "-y"])
    } else if which("dnf").is_some() {
        ("dnf", vec!["install", "-y"])
    } else if which("pacman").is_some() {
        ("pacman", vec!["-S", "--needed", "--noconfirm"])
    } else if which("zypper").is_some() {
        ("zypper", vec!["--non-interactive", "install"])
    } else if which("brew").is_some() {
        return checked(Command::new("brew").arg("install").args(names));
    } else {
        bail!(
            "No supported package manager to install {}",
            names.join(", ")
        )
    };
    admin(pm, &[args.as_slice(), names].concat())
}
fn ensure_ssh() -> Result<()> {
    if which("ssh").is_none() || which("ssh-keygen").is_none() {
        let pkgs: &[&str] = if which("apk").is_some() {
            &["openssh-client", "openssh-keygen"]
        } else if which("apt-get").is_some() {
            &["openssh-client"]
        } else if which("dnf").is_some() {
            &["openssh-clients"]
        } else {
            &["openssh"]
        };
        packages(pkgs)?;
    }
    Ok(())
}
pub fn prepare(state: &Path, work: &Path, runtime: &str, home: &Path) -> Result<Command> {
    if runtime == "storage" {
        ensure_ssh()?;
        let bun=which("bun").context("storage workers require Bun on PATH")?;
        let packaged=env::current_exe()?.with_file_name("unkernel-remote-disk");
        let provider=env::var_os("UNKERNEL_WORKERD_VOLUME_PROVIDER").map(PathBuf::from)
            .or_else(||packaged.is_file().then_some(packaged)).or_else(||which("unkernel-remote-disk")).context("install unkernel-remote-disk on PATH or set UNKERNEL_WORKERD_VOLUME_PROVIDER")?.canonicalize()?;
        checked(Command::new(&provider).arg("--help").stdout(Stdio::null()))?;
        let script=env::current_exe()?.parent().context("agent installation")?.join("sdk/native/examples/private-worker/storage.js");
        ensure!(script.is_file(),"missing packaged storage worker");
        let mut cmd=Command::new(bun);
        cmd.env("UNKERNEL_WORKERD_VOLUME_PROVIDER",provider).arg(script).arg(state.join("storage"));
        return Ok(cmd)
    }
    let tagfile = state.join("assets-release");
    let tag = if tagfile.exists() {
        fs::read_to_string(&tagfile)?.trim().to_owned()
    } else {
        let url = output(Command::new("curl").args([
            "-fsSLI",
            "-o",
            "/dev/null",
            "-w",
            "%{url_effective}",
            &format!("{RELEASES}/latest"),
        ]))?;
        let tag = url.rsplit('/').next().context("asset release")?.to_owned();
        ensure!(tag.starts_with('v'), "unexpected release {tag}");
        atomic(&tagfile, tag.as_bytes(), 0o600)?;
        tag
    };
    ensure!(
        tag.starts_with('v')
            && tag
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)),
        "Invalid asset release"
    );
    let base = format!("{RELEASES}/download/{tag}");
    let system = if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let arch = std::env::consts::ARCH;
    let alpine = Path::new("/etc/alpine-release").exists();
    let tools = state.join("tools");
    let bin = if runtime == "workerd" {
        tools.join(format!("workerd-{tag}"))
    } else if alpine {
        tools.join("bin-musl")
    } else {
        tools.join("bin")
    };
    fs::create_dir_all(&bin)?;
    let mut paths = vec![bin.clone(), home.join(".bun/bin"), home.join(".local/bin")];
    if runtime == "wasmtime" {
        paths.insert(0, tools.join("binaryen-133/bin"));
    }
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let path = env::join_paths(paths)?;
    let mut settings = std::collections::BTreeMap::<String, std::ffi::OsString>::new();
    settings.insert("PATH".into(), path.clone());
    let mut default_env = |k: &str, v: &str| {
        if env::var_os(k).is_none() {
            settings.insert(k.to_owned(), v.into());
        }
    };
    ensure_ssh()?;
    if alpine {
        for pkg in if runtime == "workerd" {
            &["libstdc++", "gcompat"][..]
        } else {
            &["libstdc++"][..]
        } {
            if !Command::new("apk")
                .args(["info", "-e", pkg])
                .stdout(Stdio::null())
                .status()?
                .success()
            {
                packages(&[pkg])?;
            }
        }
    }
    let build = work.join("vendor/build");
    let managed = work == state.join("workdir");
    if managed {
        let files = if runtime == "workerd" {
            &BOOT[..1]
        } else {
            BOOT
        };
        if files.iter().any(|p| !build.join(p).is_file()) {
            let a = "worker-linux.tar.gz";
            let f = download(
                &format!("{base}/{a}"),
                &checksum(&base, &format!("{a}.sha256"), a)?,
                state,
            )?;
            for p in files {
                extract(f.path(), p, &build.join(p), 0o600, false)?;
            }
        }
        let img = build.join("distro/alpine.erofs");
        if !img.is_file() {
            fs::create_dir_all(img.parent().unwrap())?;
            download(
                &format!("{base}/alpine.erofs"),
                &checksum(&base, "SHA256SUMS", "alpine.erofs")?,
                img.parent().unwrap(),
            )?
            .persist(img)?;
        }
        default_env("UNKERNEL_RELEASE_URL", &base);
    }
    let kernel = build.join(BOOT[0]);
    ensure!(kernel.is_file(), "Missing kernel in {}", build.display());
    if runtime == "wasmtime" {
        ensure!(
            build.join(BOOT[3]).is_file(),
            "Missing writable disk template"
        );
        for name in ["unkernel-native", "unkernel"] {
            if which_in(name, &path).is_none() {
                tool(
                    &base,
                    name,
                    if alpine { "linux-musl" } else { system },
                    arch,
                    &bin,
                    state,
                )?;
            }
        }
        let native = which_in("unkernel-native", &path).context("unkernel-native")?;
        let help = output(Command::new(&native).args(["serve", "--help"]))?;
        ensure!(
            help.contains("--listen") && help.contains("--database"),
            "Missing worker API"
        );
        let version = which_in("wasm-opt", &path)
            .and_then(|p| output(Command::new(p).arg("--version")).ok())
            .and_then(|v| v.split_whitespace().last()?.parse::<u32>().ok())
            .unwrap_or(0);
        if version < 133 {
            let (target, digest) = binaryen(system, arch)?;
            let name = format!("binaryen-version_133-{target}.tar.gz");
            let f = download(
                &format!(
                    "https://github.com/WebAssembly/binaryen/releases/download/version_133/{name}"
                ),
                digest,
                state,
            )?;
            for member in if system == "darwin" {
                &["bin/wasm-opt", "lib/libbinaryen.dylib"][..]
            } else {
                &["bin/wasm-opt"][..]
            } {
                extract(
                    f.path(),
                    &format!("binaryen-version_133/{member}"),
                    &tools.join("binaryen-133").join(member),
                    0o755,
                    false,
                )?;
            }
        }
        let mut kernels = vec![kernel];
        if build.join(BOOT[1]).is_file() {
            kernels.push(build.join(BOOT[1]));
        } else {
            default_env("UNKERNEL_GUEST_CPUS", "1");
        }
        let mut sig = vec![];
        for p in std::iter::once(&native).chain(kernels.iter()) {
            let m = p.metadata()?;
            sig.push(json!([
                p,
                m.modified()?
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos() as u64,
                m.len()
            ]));
        }
        let stamp = state.join("precompiled.json");
        if fs::read(&stamp)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok())
            != Some(sig.clone())
        {
            for k in kernels {
                checked(
                    Command::new(&native)
                        .envs(&settings)
                        .current_dir(work)
                        .arg("precompile")
                        .arg(k),
                )?;
            }
            atomic(&stamp, &serde_json::to_vec(&sig)?, 0o600)?;
        }
        let mut cmd = Command::new(native);
        cmd.envs(settings)
            .arg("serve")
            .arg("--database")
            .arg(state.join("machines.sqlite3"));
        return Ok(cmd);
    }
    if !bin.join("workerd").exists() {
        tool(&base, "workerd-unkernel", system, arch, &bin, state)?;
    }
    checked(Command::new(bin.join("workerd")).arg("--version"))?;
    if which_in("bun", &path).is_none() {
        let (flavor, digest) = bun_asset(system, arch, alpine)?;
        let name = format!("bun-{flavor}");
        let f = download(
            &format!("https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/{name}.zip"),
            digest,
            state,
        )?;
        if which("unzip").is_none() {
            packages(&["unzip"])?;
        }
        extract(
            f.path(),
            &format!("{name}/bun"),
            &bin.join("bun"),
            0o755,
            true,
        )?;
    }
    let sdk = env::current_exe()?
        .parent()
        .context("agent installation")?
        .join("sdk");
    ensure!(
        sdk.join("worker.js").is_file(),
        "Missing packaged workerd SDK in {}",
        sdk.display()
    );
    default_env(
        "UNKERNEL_WORKERD_CPUS",
        &env::var("UNKERNEL_GUEST_CPUS").unwrap_or_else(|_| "4".into()),
    );
    default_env("UNKERNEL_WORKERD_MEMORY_MIB", "512");
    let mut cmd = Command::new("sh");
    cmd.envs(settings)
        .arg(sdk.join("native/examples/workerd/serve.sh"))
        .env("UNKERNEL_WORKERD_DIR", state.join("workerd"))
        .env("UNKERNEL_WORKERD_OS", "linux")
        .env("UNKERNEL_WORKERD_KERNEL", kernel)
        .env("UNKERNEL_WORKERD_IMAGES", build.join("distro"))
        .env("UNKERNEL_WORKERD_ENROLL_SSH", "sandbox-enrollment")
        .env("UNKERNEL_WORKERD_BUNDLE", sdk.join("worker.js"));
    Ok(cmd)
}
fn binaryen(system: &str, arch: &str) -> Result<(&'static str, &'static str)> {
    Ok(match (system, arch) {
        ("linux", "x86_64") => (
            "x86_64-linux",
            "2dc9c7813f5375db93d96ead4b78222fcc3e2677bbb832297af4797782a37489",
        ),
        ("linux", "aarch64") => (
            "aarch64-linux",
            "89c07ea56faf38d0fbecf36ca8ec0721756716185f265b568e133d427f299bf8",
        ),
        ("darwin", "x86_64") => (
            "x86_64-macos",
            "13a9b90be775c6389ce3d1f879cb8627bea56708ba8c122983941d53a8199b95",
        ),
        ("darwin", "aarch64") => (
            "arm64-macos",
            "ad66da82ac13f163e424b1643f16c6dfcccc98b5966296b43e52d3cab04f84a8",
        ),
        _ => bail!("Unsupported platform"),
    })
}
fn bun_asset(system: &str, arch: &str, alpine: bool) -> Result<(&'static str, &'static str)> {
    Ok(match (system, arch, alpine) {
        ("darwin", "x86_64", false) => (
            "darwin-x64-baseline",
            "fb0121739a7e80e7511b6bfe4d2116422b48ba18a013acadef0c425348e95891",
        ),
        ("darwin", "aarch64", false) => (
            "darwin-aarch64",
            "b5d6bc2e13caf14e57c89661e89efd073ff16165b41bfe43882616410609cd10",
        ),
        ("linux", "x86_64", false) => (
            "linux-x64-baseline",
            "dcb23a18a1c2fff12d57bcef696dbbb42eb67fde29f43816ecb595459a24c463",
        ),
        ("linux", "aarch64", false) => (
            "linux-aarch64",
            "18656a3bf0ea5641f5796ae4213b75255579a70a0fded2f337933785568cdf84",
        ),
        ("linux", "x86_64", true) => (
            "linux-x64-musl-baseline",
            "96fb94108eed872ff623ed39007d6b5699a83a5d0086fcfba84921c18145e3e6",
        ),
        ("linux", "aarch64", true) => (
            "linux-aarch64-musl",
            "d655765d3a0c0fdf707e27c7aa1a4f2c84f1bbc1f759db7e6e3d3c5be414396c",
        ),
        _ => bail!("Unsupported platform"),
    })
}
