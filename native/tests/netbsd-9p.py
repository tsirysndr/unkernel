# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Test automatic NetBSD mounts, or pass Harvey-OS/ninep cmd/ufs to exercise 9P over TCP."""
import argparse
from contextlib import ExitStack
import os
from pathlib import Path
import select
import socket
import subprocess
import tempfile


def stop(process):
    if process.poll() is None:
        process.kill()
    process.wait()


def check(server, disk, cpus):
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
            command = ("cd '/mnt/share rw' && mkdir nested && cp /mnt/ro/source nested/new"
                       " && mv nested/new result && cmp /mnt/ro/source result"
                       " && ls result && rmdir nested && ! touch /mnt/ro/forbidden"
                       " && cd / && umount '/mnt/share rw' && umount /mnt/ro")
        vm = subprocess.Popen([
            "target/release/unkernel", "boot", "vendor/build/netbsd/netbsd32.wasm",
            disk, *options, "--cpus", str(cpus), "--snapshot", "--timeout", "150",
        ], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        stack.callback(stop, vm)
        output = bytearray()
        try:
            for prompt, line in [
                (b"login:", "root"),
                (b"netbsd#", command + " && echo SHARE_'OK'; shutdown -p now"),
            ]:
                while prompt not in output:
                    if not select.select([vm.stdout], [], [], 150)[0]:
                        raise TimeoutError("waiting for NetBSD console")
                    chunk = os.read(vm.stdout.fileno(), 65536)
                    if not chunk:
                        raise RuntimeError("NetBSD stopped before login")
                    output.extend(chunk)
                vm.stdin.write((line + "\n").encode())
                vm.stdin.flush()
            rest, _ = vm.communicate(timeout=150)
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
    parser.add_argument("--disk", default="vendor/build/netbsd/netbsd.img")
    parser.add_argument("--cpus", type=int, default=1)
    args = parser.parse_args()
    check(args.ufs, args.disk, args.cpus)
