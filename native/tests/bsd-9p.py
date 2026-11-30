# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Test automatic BSD 9P mounts, or NetBSD over TCP with Harvey-OS/ninep cmd/ufs."""
import argparse
from contextlib import ExitStack
import os
from pathlib import Path
import select
import shlex
import socket
import subprocess
import tempfile


def stop(process):
    if process.poll() is None:
        process.kill()
    process.wait()


def check(guest, server, disk, cpus):
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        data = os.urandom(128 * 1024)
        (root / "source").write_bytes(data)
        if server:
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
                port = probe.getsockname()[1]
            export = subprocess.Popen([server, "-addr", f"127.0.0.1:{port}", "-root", str(root)])
            stack.callback(stop, export)
            options = ["--net", "user"]
            command = (f"mkdir -p /mnt/share && mount_9p -4 -p {port} 10.0.2.2:/ /mnt/share"
                       " && cp /mnt/share/source /mnt/share/result"
                       " && cmp /mnt/share/source /mnt/share/result && umount /mnt/share")
        else:
            options = ["--net", "none", "--mount", f"{root}:/mnt/share rw",
                       "--mount", f"{root}:/mnt/ro:ro"]
            actions = ["cd '/mnt/share rw'", "mkdir nested", "cp /mnt/ro/source nested/new",
                       "mv nested/new result", "cmp /mnt/ro/source result",
                       "ls -a | grep -qx result", "rmdir nested", "! touch /mnt/ro/forbidden"]
            if guest in ("openbsd", "xnu"):
                actions.extend(["ln result hard", "ln -s result soft", "cmp hard soft",
                                "chmod 644 result", "touch result", "df .", "rm hard soft"])
            actions.extend(["cd /", "umount '/mnt/share rw'", "umount /mnt/ro"])
            command = " && ".join(actions)
        kernel = f"{guest}-mp32.wasm" if cpus > 1 else f"{guest}32.wasm"
        poweroff = "halt -p" if guest == "openbsd" else "shutdown -p now"
        kernel = Path(f"vendor/build/{guest}/{kernel}")
        login, prompt = "root", f"{guest}#".encode()
        if guest == "xnu":
            obj = "obj-smp" if cpus > 1 else "obj"
            kernel = Path("vendor/build/xnu") / obj / "RELEASE_ARM64_WASM/kernel.wasm"
            login, prompt = "mac", b"mac@unkernel"
            command = "sudo -n /bin/zsh -c " + shlex.quote(command)
            poweroff = "sudo -n halt"
        timeout = 600 if guest == "xnu" else 150
        vm = subprocess.Popen([
            "target/release/unkernel", "boot", kernel,
            disk, *options, "--cpus", str(cpus), "--snapshot", "--timeout", str(timeout),
        ], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        stack.callback(stop, vm)
        output = bytearray()
        try:
            for prompt, line in [
                (b"login:", login),
                (prompt, f"{command} && echo SHARE_'OK'; {poweroff}"),
            ]:
                while prompt not in output:
                    if not select.select([vm.stdout], [], [], timeout)[0]:
                        raise TimeoutError("waiting for guest console")
                    chunk = os.read(vm.stdout.fileno(), 65536)
                    if not chunk:
                        raise RuntimeError("guest stopped before login")
                    output.extend(chunk)
                vm.stdin.write((line + "\n").encode())
                vm.stdin.flush()
            rest, _ = vm.communicate(timeout=timeout)
            output.extend(rest)
            assert vm.returncode == 0 and b"\nSHARE_OK" in output
            assert (root / "result").read_bytes() == data
            assert not (root / "forbidden").exists()
        except BaseException:
            print(output.decode(errors="replace"))
            raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ufs", help="use an external TCP server instead of the built-in vsock server")
    parser.add_argument("--os", choices=["netbsd", "openbsd", "xnu"], default="netbsd")
    parser.add_argument("--disk")
    parser.add_argument("--cpus", type=int, default=1)
    args = parser.parse_args()
    if args.ufs and args.os != "netbsd":
        parser.error("--ufs requires NetBSD")
    image = "root-apfs.img" if args.os == "xnu" else f"{args.os}.img"
    check(args.os, args.ufs, args.disk or f"vendor/build/{args.os}/{image}", args.cpus)
