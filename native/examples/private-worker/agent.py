#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run with sh for first-time setup, or directly with an existing Python 3.
""":"
set -eu
as_root() {
    if [ "$(id -u)" = 0 ]; then "$@"
    elif command -v sudo >/dev/null; then sudo "$@"
    else doas "$@"; fi
}
ensure_python() {
    if ! command -v python3 >/dev/null 2>&1 || ! python3 -c 'import ssl, fcntl, pathlib' >/dev/null 2>&1; then
        echo "Installing Python 3 for the worker agent..."
        if command -v apt-get >/dev/null; then as_root apt-get update && as_root apt-get install -y python3 ca-certificates
        elif command -v dnf >/dev/null; then as_root dnf install -y python3 ca-certificates
        elif command -v apk >/dev/null; then as_root apk add python3 ca-certificates
        elif command -v pacman >/dev/null; then as_root pacman -S --needed --noconfirm python ca-certificates
        elif command -v zypper >/dev/null; then as_root zypper --non-interactive install python3 ca-certificates
        elif command -v brew >/dev/null; then brew install python && PATH="$(brew --prefix)/bin:$PATH"
        elif [ "$(uname -s)" = Darwin ]; then
            echo "Approve the macOS command line tools installation. Setup will resume when Python is available."
            xcode-select --install
            until xcode-select -p >/dev/null 2>&1 && python3 -c 'import ssl, fcntl, pathlib' >/dev/null 2>&1; do sleep 5; done
        else echo "No supported Python package manager found." >&2; exit 1; fi
    fi
}
# Keep installers away from the incoming script stream. sudo reads the terminal.
ensure_python </dev/null
case "$0" in
    sh|*/sh|-sh) ;;
    *) exec python3 "$0" "$@" ;;
esac
exec python3 -c 'import sys; s=sys.stdin.buffer.read(); exec(compile(s,"<worker-agent>","exec"),dict(__name__="__main__",PIPE_SOURCE=s))' "$@" <<'# END OF WORKER AGENT'
":"""
import argparse
import fcntl
import getpass
import hashlib
import platform
import plistlib
import pwd
import re
import tarfile
import tempfile
import json
import os
import secrets
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import time
import zipfile
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlparse
from urllib.request import Request, urlopen


ASSET_REPO = "https://github.com/tsirysndr/unkernel-assets/releases"
BINARYEN = {
    ("linux", "x86_64"): ("x86_64-linux", "2dc9c7813f5375db93d96ead4b78222fcc3e2677bbb832297af4797782a37489"),
    ("linux", "aarch64"): ("aarch64-linux", "89c07ea56faf38d0fbecf36ca8ec0721756716185f265b568e133d427f299bf8"),
    ("darwin", "x86_64"): ("x86_64-macos", "13a9b90be775c6389ce3d1f879cb8627bea56708ba8c122983941d53a8199b95"),
    ("darwin", "aarch64"): ("arm64-macos", "ad66da82ac13f163e424b1643f16c6dfcccc98b5966296b43e52d3cab04f84a8"),
}
LINUX_FILES = ("bundle/unkernel.wasm", "kernel-smp/vmlinux32.wasm",
               "initramfs/base.cpio", "disk/kwdata.kwsparse.gz")


def download(url, destination, digest):
    print("Downloading " + url.rsplit("/", 1)[-1], flush=True)
    checksum = hashlib.sha256()
    destination.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as output:
        partial = Path(output.name)
    try:
        with urlopen(url, timeout=60) as response, partial.open("wb") as output:
            for chunk in iter(lambda: response.read(1024 * 1024), b""):
                checksum.update(chunk)
                output.write(chunk)
        if checksum.hexdigest() != digest:
            raise ValueError("checksum mismatch for " + url)
        partial.replace(destination)
    finally:
        if partial.exists():
            partial.unlink()


def checksums(url):
    with urlopen(url, timeout=30) as response:
        lines = response.read(1024 * 1024).decode().splitlines()
    return {name.lstrip("./"): digest for digest, name in (line.split() for line in lines)}


def install_archive(url, digest, members, scratch):
    # Copy only explicitly named regular files. Never follow paths or links from an archive.
    with tempfile.TemporaryDirectory(dir=scratch) as tmp:
        archive = Path(tmp)/"download"
        download(url, archive, digest)
        with tarfile.open(archive, "r:gz") as tar:
            for source, (dest, mode) in members.items():
                entry = tar.getmember(source)
                if not entry.isfile():
                    raise ValueError("invalid archive entry: " + source)
                dest.parent.mkdir(parents=True, exist_ok=True)
                with tempfile.NamedTemporaryFile(dir=dest.parent, delete=False) as output:
                    partial = Path(output.name)
                try:
                    with tar.extractfile(entry) as data, partial.open("wb") as output:
                        shutil.copyfileobj(data, output)
                    partial.chmod(mode)
                    partial.replace(dest)
                finally:
                    if partial.exists():
                        partial.unlink()


def as_admin(*args):
    prefix = []
    if os.geteuid() != 0:
        helper = shutil.which("sudo") or shutil.which("doas")
        if not helper:
            raise RuntimeError("This operation needs administrative access through sudo or doas.")
        prefix.append(helper)
    subprocess.run(prefix + list(args), check=True)


def install_ssh():
    if all(shutil.which(cmd) for cmd in ("ssh", "ssh-keygen")):
        return
    for manager, args in (
        ("apt-get", ["install", "-y", "openssh-client"]),
        ("dnf", ["install", "-y", "openssh-clients"]),
        ("apk", ["add", "openssh-client", "openssh-keygen"]),
        ("pacman", ["-S", "--needed", "--noconfirm", "openssh"]),
        ("zypper", ["--non-interactive", "install", "openssh"]),
        ("brew", ["install", "openssh"]),
    ):
        if shutil.which(manager):
            print("Installing the missing SSH client with " + manager, flush=True)
            if manager == "brew":
                subprocess.run([manager] + args, check=True)
            else:
                if manager == "apt-get":
                    as_admin(manager, "update")
                as_admin(manager, *args)
            break
    if not all(shutil.which(cmd) for cmd in ("ssh", "ssh-keygen")):
        raise RuntimeError("Install OpenSSH (ssh and ssh-keygen) with your system package manager, then rerun.")


def asset_base(state):
    tagfile = state/"assets-release"
    if tagfile.exists():
        tag = tagfile.read_text().strip()
    else:
        with urlopen(Request(ASSET_REPO+"/latest", method="HEAD"), timeout=30) as response:
            tag = urlparse(response.geturl()).path.split("/")[-1]
        if not re.fullmatch(r"v[\w.-]+", tag):
            raise RuntimeError("Cannot resolve the worker asset release")
        tagfile.write_text(tag)
    return ASSET_REPO+"/download/"+tag


def prepare_native(state, workdir, system, arch, base):
    tools = state/"tools"
    alpine = system == "linux" and Path("/etc/alpine-release").is_file()
    asset_platform = "linux-musl" if alpine else system
    bin_dir = tools/("bin-musl" if alpine else "bin")
    if alpine and subprocess.run(["apk", "info", "-e", "libstdc++"], stdout=subprocess.DEVNULL).returncode:
        as_admin("apk", "add", "libstdc++")
    opt_dir = tools/"binaryen-133"
    os.environ["PATH"] = os.pathsep.join(map(str, (opt_dir/"bin", bin_dir, Path.home()/".local/bin", os.environ["PATH"])))
    install_ssh()
    for tool in ("unkernel-native", "unkernel"):
        existing = shutil.which(tool)
        if alpine and existing:
            try:
                if subprocess.run([existing, "--help"], stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL).returncode:
                    existing = None
            except OSError:
                existing = None
        if not existing:
            archive = f"{tool}-{asset_platform}-{arch}.tar.gz"
            manifest = archive+".sha256" if alpine or tool == "unkernel-native" else "SHA256SUMS"
            install_archive(base+"/"+archive, checksums(base+"/"+manifest)[archive],
                            {tool: (bin_dir/tool, 0o755)}, state)
    native = shutil.which("unkernel-native")
    help_text = subprocess.check_output([native, "serve", "--help"], text=True)
    if "--database" not in help_text or "--listen" not in help_text:
        raise RuntimeError("unkernel-native is missing the worker API")
    opt = shutil.which("wasm-opt")
    version = subprocess.run([opt, "--version"], stdout=subprocess.PIPE, text=True).stdout if opt else ""
    match = re.search(r"version (\d+)", version)
    if not match or int(match[1]) < 133:
        target, digest = BINARYEN[system, arch]
        archive = f"binaryen-version_133-{target}.tar.gz"
        members = {"binaryen-version_133/bin/wasm-opt": (opt_dir/"bin/wasm-opt", 0o755)}
        if system == "darwin":
            members["binaryen-version_133/lib/libbinaryen.dylib"] = (opt_dir/"lib/libbinaryen.dylib", 0o755)
        install_archive("https://github.com/WebAssembly/binaryen/releases/download/version_133/"+archive,
                        digest, members, state)
        subprocess.run([opt_dir/"bin/wasm-opt", "--version"], check=True)

    build = prepare_images(state, workdir, base, LINUX_FILES)
    kernel = build/LINUX_FILES[0]
    if not (build/LINUX_FILES[1]).is_file():
        os.environ.setdefault("UNKERNEL_GUEST_CPUS", "1")
    # The native cache is host-specific. Recompile after changes to the kernel or runner.
    kernels = [kernel]
    if (build/LINUX_FILES[1]).is_file():
        kernels.append(build/LINUX_FILES[1])
    stamp = state/"precompiled.json"
    def signature(path):
        st = path.stat()
        return [str(path), st.st_mtime_ns, st.st_size]
    current = [signature(Path(native)), *(signature(k) for k in kernels)]
    if not stamp.is_file() or stamp.read_text() != json.dumps(current):
        for kernel in kernels:
            print("Precompiling "+kernel.name+" for this worker…", flush=True)
            subprocess.run([native, "precompile", kernel], cwd=workdir, check=True)
        stamp.write_text(json.dumps(current))
    return [native, "serve", "--database", str(state/"machines.sqlite3")]


def prepare_images(state, workdir, base, files):
    workdir.mkdir(parents=True, exist_ok=True)
    build = workdir/"vendor/build"
    managed = workdir == state/"workdir"
    if managed:
        if any(not (build/name).is_file() for name in files):
            name = "worker-linux.tar.gz"
            install_archive(base+"/"+name, checksums(base+"/"+name+".sha256")[name],
                            {name: (build/name, 0o600) for name in files}, state)
        alpine = build/"distro/alpine.erofs"
        if not alpine.is_file():
            sums = checksums(base+"/SHA256SUMS")
            download(base+"/alpine.erofs", alpine, sums["alpine.erofs"])
        os.environ.setdefault("UNKERNEL_RELEASE_URL", base)
    kernel = build/LINUX_FILES[0]
    if not kernel.is_file() or (LINUX_FILES[-1] in files and not (build/LINUX_FILES[-1]).is_file()):
        raise RuntimeError("Worker directory is missing required Linux boot assets. "
                           "Use --workdir with a prepared tree, or run from an empty directory for automatic setup.")
    return build


# Use matching SDK and launcher sources, independent of the host's checkout.
WORKERD_SOURCE = "a9999e074a06086c4f9492f457df9a9117fc44d3"
WORKERD_SOURCE_SHA = "9c390a31e98700625064ec893bde85143a89fb83a6ee5bcd1177581f3f34d8fc"
BUN_DIGESTS = {
    "darwin-x64-baseline": "fb0121739a7e80e7511b6bfe4d2116422b48ba18a013acadef0c425348e95891",
    "darwin-aarch64": "b5d6bc2e13caf14e57c89661e89efd073ff16165b41bfe43882616410609cd10",
    "linux-x64-baseline": "dcb23a18a1c2fff12d57bcef696dbbb42eb67fde29f43816ecb595459a24c463",
    "linux-aarch64": "18656a3bf0ea5641f5796ae4213b75255579a70a0fded2f337933785568cdf84",
    "linux-x64-musl-baseline": "96fb94108eed872ff623ed39007d6b5699a83a5d0086fcfba84921c18145e3e6",
    "linux-aarch64-musl": "d655765d3a0c0fdf707e27c7aa1a4f2c84f1bbc1f759db7e6e3d3c5be414396c",
}


def workerd_sources(tools):
    dest = tools/("sdk-"+WORKERD_SOURCE)
    if not dest.is_dir():
        with tempfile.TemporaryDirectory(dir=tools) as tmp:
            archive = Path(tmp)/"src.tar.gz"
            download("https://codeload.github.com/tsirysndr/unkernel/tar.gz/"+WORKERD_SOURCE,
                     archive, WORKERD_SOURCE_SHA)
            root = Path(tmp)/"sdk"
            with tarfile.open(archive, "r:gz") as tar:
                for entry in tar:
                    path = Path(entry.name)
                    if path.parts[:1] != ("unkernel-"+WORKERD_SOURCE,) or ".." in path.parts:
                        raise ValueError("invalid SDK archive path")
                    rel = Path(*path.parts[1:])
                    if not entry.isfile() or not (rel.parts[:1] == ("js",) or
                            rel.parts[:3] == ("native", "examples", "workerd") or
                            str(rel) in ("native/crates/api/src/monitor.sh", "native/crates/api/guest/herder-control",
                                         "native/crates/api/guest/herder-setup.sh")):
                        continue
                    output = root/rel
                    output.parent.mkdir(parents=True, exist_ok=True)
                    with tar.extractfile(entry) as data, output.open("wb") as out:
                        shutil.copyfileobj(data, out)
            root.rename(dest)
    return dest


def prepare_workerd(state, workdir, system, arch, base):
    tools = state/"tools"
    bindir = tools/("workerd-"+base.rsplit("/", 1)[1])
    bindir.mkdir(parents=True, exist_ok=True)
    os.environ["PATH"] = os.pathsep.join(map(str, (bindir, Path.home()/".bun/bin", os.environ["PATH"])))
    install_ssh()
    musl = system == "linux" and Path("/etc/alpine-release").is_file()
    if musl:
        missing = [package for package in ("gcompat", "libstdc++")
                   if subprocess.run(["apk", "info", "-e", package], stdout=subprocess.DEVNULL).returncode]
        if missing:
            as_admin("apk", "add", "--no-cache", *missing)
    binary = bindir/"workerd"
    if not binary.is_file():
        archive = f"workerd-unkernel-{system}-{arch}.tar.gz"
        install_archive(base+"/"+archive, checksums(base+"/"+archive+".sha256")[archive],
                        {"./workerd": (binary, 0o755)}, state)
    subprocess.run([binary, "--version"], check=True)
    if not shutil.which("bun"):
        flavor = system + ("-x64" if arch == "x86_64" else "-aarch64")
        if musl:
            flavor += "-musl"
        if arch == "x86_64":
            flavor += "-baseline"
        name = "bun-"+flavor
        with tempfile.TemporaryDirectory(dir=tools) as tmp:
            archive = Path(tmp)/"bun.zip"
            download("https://github.com/oven-sh/bun/releases/download/bun-v1.4.5/"+name+".zip",
                     archive, BUN_DIGESTS[flavor])
            with zipfile.ZipFile(archive) as z, z.open(name+"/bun") as data, (Path(tmp)/"bun").open("wb") as out:
                shutil.copyfileobj(data, out)
            (Path(tmp)/"bun").chmod(0o755)
            (Path(tmp)/"bun").replace(bindir/"bun")
    src = workerd_sources(tools)
    build = prepare_images(state, workdir, base, (LINUX_FILES[0],))
    os.environ.setdefault("UNKERNEL_WORKERD_CPUS", os.environ.get("UNKERNEL_GUEST_CPUS", "4"))
    os.environ.setdefault("UNKERNEL_WORKERD_MEMORY_MIB", "512")
    os.environ.update(UNKERNEL_WORKERD_DIR=str(state/"workerd"), UNKERNEL_WORKERD_OS="linux",
                      UNKERNEL_WORKERD_KERNEL=str(build/LINUX_FILES[0]), UNKERNEL_WORKERD_IMAGES=str(build/"distro"),
                      UNKERNEL_WORKERD_ENROLL_SSH="sandbox-enrollment")
    bundle = tools/("worker-"+WORKERD_SOURCE+".js")
    if not bundle.is_file():
        pending = bundle.with_suffix(".new.js")
        subprocess.run(["bun", "build", src/"js/workerd/worker.js", "--target=browser", "--external=kernel.wasm",
                        "--external=cloudflare:sockets", "--outfile="+str(pending)], check=True)
        pending.replace(bundle)
    os.environ["UNKERNEL_WORKERD_BUNDLE"] = str(bundle)
    return ["sh", str(src/"native/examples/workerd/serve.sh")]


def service_manager():
    if sys.platform == "darwin":
        return "launchd"
    if Path("/run/systemd/system").is_dir():
        return "systemd"
    if Path("/run/openrc").is_dir() and shutil.which("rc-service"):
        return "openrc"
    raise RuntimeError("No supported service manager is running. Use --foreground for an interactive worker.")


def service_name(state):
    suffix = hashlib.sha256(os.fsencode(state)).hexdigest()[:12]
    return "unkernel-private-" + suffix


def install_service(manager, state, origin, lock):
    # Keep the exact enrolled script, including when the installer arrived on stdin.
    script = state/"agent.py"
    source = globals().get("PIPE_SOURCE")
    pending = state/"agent.new"
    pending.write_bytes(source if source is not None else Path(__file__).read_bytes())
    pending.replace(script)
    account = pwd.getpwuid(os.getuid())
    name = service_name(state)
    launcher = state/"run-service"
    args = [sys.executable, str(script), "--foreground", "--origin", origin, "--state", str(state)]
    # Services have a minimal environment. Preserve tool locations and the worker settings.
    environment = {k: v for k, v in os.environ.items() if k in ("PATH", "HOME", "XDG_CACHE_HOME")
                   or k.startswith("UNKERNEL_")}
    pending = state/"run-service.new"
    pending.write_text("#!/bin/sh\n" + "".join(f"export {k}={shlex.quote(v)}\n" for k, v in environment.items()
                       if re.fullmatch(r"[A-Z_][A-Z_0-9]*", k))
                       + "exec " + " ".join(map(shlex.quote, args)) + "\n")
    pending.chmod(0o700)
    pending.replace(launcher)
    if manager == "launchd":
        label = "dev.unkernel." + name
        dest = Path("/Library/LaunchDaemons")/(label + ".plist")
        content = plistlib.dumps(dict(Label=label, ProgramArguments=[str(launcher)],
                                      UserName=account.pw_name, RunAtLoad=True, KeepAlive=True,
                                      ThrottleInterval=10))
        activate = [["launchctl", "bootstrap", "system", str(dest)]]
        status = "sudo launchctl print system/" + label
    elif manager == "systemd":
        dest = Path("/etc/systemd/system")/(name + ".service")
        path = str(launcher).replace("\\", "\\\\").replace('"', '\\"').replace("%", "%%")
        if any(ord(c) < 32 for c in path):
            raise ValueError("systemd requires a worker path without control characters")
        content = (f"[Unit]\nDescription=Unkernel private worker\nAfter=network.target\n"
                   f"[Service]\nUser={account.pw_uid}\nExecStart=:\"{path}\"\nRestart=always\nRestartSec=5\n"
                   "[Install]\nWantedBy=multi-user.target\n").encode()
        activate = [["systemctl", "daemon-reload"], ["systemctl", "enable", "--now", dest.name]]
        status = "systemctl status " + dest.name
    else:
        dest = Path("/etc/init.d")/name
        # openrc-run evaluates command_args. Expand the path only inside a quoted shell variable.
        content = (f"#!/sbin/openrc-run\nsupervisor=supervise-daemon\nworker_launcher={shlex.quote(str(launcher))}\n"
                   """command=/bin/sh\ncommand_args='"$worker_launcher"'\n"""
                   f"command_user={account.pw_uid}\nrespawn_delay=5\nrespawn_max=0\n"
                   "depend() { need localmount; after net; }\n").encode()
        activate = [["rc-update", "add", name, "default"], ["rc-service", name, "start"]]
        status = "rc-service " + name + " status"
    root = []
    if os.geteuid() != 0:
        tool = shutil.which("sudo") or shutil.which("doas")
        if not tool:
            raise RuntimeError("Service installation needs sudo or doas. Enrollment is saved. Use --foreground to run now.")
        root = [tool]
    with tempfile.NamedTemporaryFile() as tmp:
        tmp.write(content)
        tmp.flush()
        subprocess.run(root + ["install", "-o", "root", "-m", "755" if manager == "openrc" else "644",
                               tmp.name, str(dest)], check=True)
    # The service uses the same lock and registration. Release only after the temporary API has exited.
    lock.close()
    if manager == "launchd":
        if subprocess.run(root + ["launchctl", "print", "system/"+label], stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL).returncode == 0:
            subprocess.run(root + ["launchctl", "bootout", "system/"+label], check=True)
        subprocess.run(root + ["launchctl", "enable", "system/"+label], check=True)
    for cmd in activate:
        subprocess.run(root + cmd, check=True)
    print("Private worker service enabled. Check it with " + status, flush=True)


def available_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def main():
    parser = argparse.ArgumentParser(description="Prepare this machine and connect it to your private Unkernel workspace.")
    parser.add_argument("--origin", default="https://ssh.tsiry-sandratraina.com")
    parser.add_argument("--state", type=Path, default=Path.home()/".local/state/unkernel-private")
    parser.add_argument("--runtime", choices=("workerd", "wasmtime"),
                        help="use workerd for a new worker (existing workers keep their runtime)")
    parser.add_argument("--workdir", type=Path, help="existing prepared Unkernel asset directory")
    parser.add_argument("--prepare-only", action="store_true", help="install and check dependencies without enrolling")
    parser.add_argument("--foreground", action="store_true", help="run in this terminal instead of installing a boot service")
    args = parser.parse_args()
    manager = None if args.foreground or args.prepare_only else service_manager()
    origin = urlparse(args.origin)
    if origin.scheme != "https" or not origin.hostname or origin.username:
        parser.error("an HTTPS gateway origin is required")
    os.umask(0o077)
    state = args.state.resolve()
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    lock = (state/"agent.lock").open("a")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        raise RuntimeError("This worker is already running. Stop the current agent before reinstalling its service.")
    location = state/"asset-directory"
    if args.workdir:
        workdir = args.workdir.resolve()
    elif location.exists():
        workdir = Path(location.read_text())
    elif Path("vendor/build/bundle/unkernel.wasm").is_file():
        workdir = Path.cwd()
    else:
        workdir = state/"workdir"
    print("Preparing private worker in "+str(workdir), flush=True)
    runtime_file = state/"runtime"
    previous = runtime_file.read_text().strip() if runtime_file.exists() else None
    if previous is None and ((state/"machines.sqlite3").exists() or (state/"registration.json").exists()):
        previous = "wasmtime"
    runtime = args.runtime or previous or "workerd"
    if previous and runtime != previous:
        parser.error("This state directory belongs to "+previous+". Migrate its disks and registration before switching runtimes.")
    system = platform.system().lower()
    arch = {"arm64":"aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    if system not in ("darwin", "linux") or arch not in ("aarch64", "x86_64"):
        parser.error("A 64-bit Linux or macOS worker on Intel or ARM is required.")
    base = asset_base(state)
    if runtime == "workerd":
        command = prepare_workerd(state, workdir, system, arch, base)
    elif runtime == "wasmtime":
        command = prepare_native(state, workdir, system, arch, base)
    else:
        parser.error("Unknown saved worker runtime")
    pending = runtime_file.with_suffix(".new")
    pending.write_text(runtime)
    pending.replace(runtime_file)
    location.write_text(str(workdir))
    if args.prepare_only:
        print("Worker tools and Linux assets are ready.")
        return
    config = state/"registration.json"
    if not config.exists():
        for port in (origin.port or 443, 22022):
            try:
                with socket.create_connection((origin.hostname, port), timeout=10):
                    pass
            except OSError as exc:
                raise RuntimeError(f"Cannot reach {origin.hostname} on outbound TCP port {port}") from exc
    key = state/"worker_ed25519"
    if not key.exists():
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
    secret = state/"api-token"
    if not secret.exists():
        secret.write_text(secrets.token_hex(32))
    token = secret.read_text()
    if config.exists() and json.loads(config.read_text())["origin"] != args.origin:
        parser.error("worker is enrolled at another gateway")
    if config.exists() and manager:
        install_service(manager, state, args.origin, lock)
        return
    ticket = None if config.exists() else getpass.getpass("Single-use enrollment token: ").strip()
    port, control = available_port(), available_port()
    while port == control:
        control = available_port()
    real_ssh = shutil.which("ssh")
    shimdir = state/"bin"
    shimdir.mkdir(exist_ok=True)
    shim = shimdir/"ssh"
    shim.write_text("#!/bin/sh\nexec "+shlex.quote(real_ssh)+" -F "+shlex.quote(str(state/"ssh_config"))+' "$@"\n')
    shim.chmod(0o700)
    env = dict(os.environ, UNKERNEL_API_TOKEN=token, UNKERNEL_SSH_TAILNET_BROKER="sandbox-enrollment",
               PATH=str(shimdir)+os.pathsep+os.environ["PATH"])
    listen = f"127.0.0.1:{port}"
    command += ["--socket-addr=api="+listen] if runtime == "workerd" else ["--listen", listen]
    api = subprocess.Popen(command, env=env, cwd=workdir)
    tunnel = None
    try:
        for _ in range(1500 if runtime == "workerd" else 100):
            if api.poll() is not None:
                raise RuntimeError("worker API stopped")
            try:
                req = Request(f"http://127.0.0.1:{port}/v1/ssh-node", headers={"Authorization":"Bearer "+token})
                with urlopen(req, timeout=2) as r:
                    identity = json.load(r)["id"]
                break
            except OSError:
                time.sleep(0.2)
        else:
            raise RuntimeError("worker API did not start")
        if not config.exists():
            while True:
                payload = dict(ticket=ticket, identity=identity, token=token, public_key=key.with_suffix(".pub").read_text().strip())
                req = Request(args.origin+"/v1/workspaces/private-worker/enroll", data=json.dumps(payload).encode(),
                              headers={"Content-Type":"application/json"})
                try:
                    with urlopen(req, timeout=15) as r:
                        registration = dict(json.load(r), origin=args.origin)
                    break
                except HTTPError as exc:
                    if exc.code != 401:
                        raise
                    print("Enrollment token rejected. Generate a fresh token in the dashboard.", flush=True)
                    ticket = getpass.getpass("Single-use enrollment token: ").strip()
            pending = state/"registration.tmp"
            pending.write_text(json.dumps(registration))
            pending.replace(config)
        if manager:
            api.terminate()
            api.wait()
            install_service(manager, state, args.origin, lock)
            return
        registration = json.loads(config.read_text())
        known = state/"known_hosts"
        known.write_text("byoc-gateway "+registration["host_key"]+"\n")
        (state/"ssh_config").write_text(
            f'Host sandbox-enrollment\n HostName {origin.hostname}\n Port 22022\n User unkernel-byoc\n'
            f' IdentityFile "{key}"\n UserKnownHostsFile "{known}"\n HostKeyAlias byoc-gateway\n'
            ' IdentitiesOnly yes\n BatchMode yes\n StrictHostKeyChecking yes\n ServerAliveInterval 10\n ServerAliveCountMax 3\n')
        # The control tunnel stays on loopback. Headscale only serves key exchange and Noise here.
        (state/"control-port").write_text(str(control))
        shim.write_text("#!/usr/bin/env python3\n"+f"import sys, os, subprocess, json\nssh={[real_ssh,'-F',str(state/'ssh_config')]!r}+sys.argv[1:]\n"
                       +"if 'sandbox-enrollment' in sys.argv and 'enroll' in sys.argv:\n"
                       +" r=subprocess.run(ssh,stdout=subprocess.PIPE,check=True)\n d=json.loads(r.stdout)\n"
                       +f" d['server']='http://127.0.0.1:{control}'\n print(json.dumps(d))\nelse:\n os.execv(ssh[0],ssh)\n")
        print("Private worker agent running.", flush=True)
        while api.poll() is None:
            tunnel = subprocess.Popen([real_ssh,"-F",state/"ssh_config","-NT","-oExitOnForwardFailure=yes","-R",
                f"127.0.0.1:{registration['port']}:127.0.0.1:{port}","-L",f"127.0.0.1:{control}:127.0.0.1:28448","sandbox-enrollment"])
            while tunnel.poll() is None and api.poll() is None:
                time.sleep(1)
            if api.poll() is None:
                time.sleep(3)
    finally:
        for child in (tunnel, api):
            if child and child.poll() is None:
                child.terminate()
                child.wait()


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    try:
        main()
    except (EOFError, OSError, ValueError, RuntimeError, subprocess.CalledProcessError, tarfile.TarError, KeyError) as exc:
        sys.exit("Worker setup: " + str(exc))
# END OF WORKER AGENT
