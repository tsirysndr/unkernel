#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run with sh for first-time setup, or directly with an existing Python 3.
""":"
set -eu
as_root() {
    if [ "$(id -u)" = 0 ]; then "$@"; else sudo "$@"; fi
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
exec python3 - "$@" <<'# END OF WORKER AGENT'
":"""
import argparse
import fcntl
import getpass
import hashlib
import platform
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
            prefix = ["sudo"] if manager != "brew" and os.geteuid() != 0 else []
            print("Installing the missing SSH client: " + " ".join(prefix+[manager]+args), flush=True)
            if manager == "apt-get":
                subprocess.run(prefix+[manager, "update"], check=True)
            subprocess.run(prefix+[manager]+args, check=True)
            break
    if not all(shutil.which(cmd) for cmd in ("ssh", "ssh-keygen")):
        raise RuntimeError("Install OpenSSH (ssh and ssh-keygen) with your system package manager, then rerun.")


def prepare(state, workdir):
    system = platform.system().lower()
    arch = platform.machine().lower()
    if arch == "arm64":
        arch = "aarch64"
    if (system, arch) not in BINARYEN:
        raise RuntimeError("A 64-bit Linux or macOS worker on Intel or ARM is required.")
    tools = state/"tools"
    bin_dir = tools/"bin"
    opt_dir = tools/"binaryen-133"
    os.environ["PATH"] = os.pathsep.join(map(str, (opt_dir/"bin", bin_dir, Path.home()/".local/bin", os.environ["PATH"])))
    install_ssh()
    tagfile = state/"assets-release"
    if tagfile.exists():
        tag = tagfile.read_text().strip()
    else:
        with urlopen(Request(ASSET_REPO+"/latest", method="HEAD"), timeout=30) as response:
            tag = urlparse(response.geturl()).path.split("/")[-1]
        if not re.fullmatch(r"v[\w.-]+", tag):
            raise RuntimeError("Cannot resolve the worker asset release")
        tagfile.write_text(tag)
    base = ASSET_REPO+"/download/"+tag
    for tool in ("unkernel-native", "unkernel"):
        if not shutil.which(tool):
            archive = f"{tool}-{system}-{arch}.tar.gz"
            manifest = archive+".sha256" if tool == "unkernel-native" else "SHA256SUMS"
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

    workdir.mkdir(parents=True, exist_ok=True)
    build = workdir/"vendor/build"
    managed = workdir == state/"workdir"
    if managed:
        if any(not (build/name).is_file() for name in LINUX_FILES):
            name = "worker-linux.tar.gz"
            install_archive(base+"/"+name, checksums(base+"/"+name+".sha256")[name],
                            {name: (build/name, 0o600) for name in LINUX_FILES}, state)
        alpine = build/"distro/alpine.erofs"
        if not alpine.is_file():
            sums = checksums(base+"/SHA256SUMS")
            download(base+"/alpine.erofs", alpine, sums["alpine.erofs"])
        os.environ.setdefault("UNKERNEL_RELEASE_URL", base)
    kernel = build/LINUX_FILES[0]
    if not kernel.is_file() or not (build/LINUX_FILES[-1]).is_file():
        raise RuntimeError("Worker directory needs a Linux bundle and writable disk template. "
                           "Use --workdir with a prepared tree, or run from an empty directory for automatic setup.")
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
    return native


def available_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def main():
    parser = argparse.ArgumentParser(description="Prepare this machine and connect it to your private Unkernel workspace.")
    parser.add_argument("--origin", default="https://ssh.tsiry-sandratraina.com")
    parser.add_argument("--state", type=Path, default=Path.home()/".local/state/unkernel-private")
    parser.add_argument("--workdir", type=Path, help="existing prepared Unkernel asset directory")
    parser.add_argument("--prepare-only", action="store_true", help="install and check dependencies without enrolling")
    args = parser.parse_args()
    origin = urlparse(args.origin)
    if origin.scheme != "https" or not origin.hostname or origin.username:
        parser.error("an HTTPS gateway origin is required")
    os.umask(0o077)
    state = args.state.resolve()
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    lock = (state/"agent.lock").open("a")
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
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
    binary = prepare(state, workdir)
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
    api = subprocess.Popen([binary, "serve", "--listen", f"127.0.0.1:{port}", "--database", state/"machines.sqlite3"], env=env, cwd=workdir)
    tunnel = None
    try:
        for _ in range(100):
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
        print("Private worker enrolled. Keep this agent running.", flush=True)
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
