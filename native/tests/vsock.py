# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Run from the repo root after cargo build --release. Requires the selected guest kernel and disk."""
import argparse
from pathlib import Path
import os
import socket
import select
import shutil
import subprocess
import tempfile
import time


def check(cpus):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        root.chmod(0o777)
        data = os.urandom(512 * 1024)
        (root / "source").write_bytes(data)
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        script = (
            "until grep -q ' /mnt/ro ' /proc/mounts; do sleep 1; done; "
            "cp /mnt/ro/source /mnt/rw/result && "
            "! (echo bad > /mnt/ro/forbidden) && "
            "busybox nc -lk -s 127.0.0.1 -p 8031 -e cat & "
            "until test -e /mnt/rw/done; do sleep 1; done; poweroff -f\\n"
        )
        args = [
            "target/release/unkernel", "boot", "vendor/build/bundle/unkernel.wasm",
            "vendor/build/distro/alpine.erofs", "--net", "none", "--snapshot",
            "--cpus", str(cpus), "--mount", f"{temp}:/mnt/rw",
            "--mount", f"{temp}:/mnt/ro:ro", "--forward", f"{port}:8031",
            "--input-delay", "2", "--input", script, "--timeout", "90",
        ]
        with tempfile.TemporaryFile() as log, subprocess.Popen(args, stdout=log, stderr=log) as vm:
            try:
                deadline = time.monotonic() + 85
                while vm.poll() is None and time.monotonic() < deadline:
                    try:
                        with socket.create_connection(("127.0.0.1", port), timeout=10) as conn:
                            conn.sendall(data)
                            conn.shutdown(socket.SHUT_WR)
                            with conn.makefile("rb") as result:
                                echoed = result.read()
                            if not echoed:
                                time.sleep(0.2)
                                continue
                            assert echoed == data, f"received {len(echoed)} bytes"
                        break
                    except OSError:
                        time.sleep(0.2)
                else:
                    raise RuntimeError("guest loopback echo did not return the payload")
                assert (root / "result").read_bytes() == data
                assert not (root / "forbidden").exists()
                (root / "done").touch()
                assert vm.wait(timeout=10) == 0
            except BaseException:
                vm.terminate()
                vm.wait()
                log.seek(0)
                print(log.read().decode(errors="replace"))
                raise


def check_freebsd(cpus):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        data = os.urandom(512 * 1024)
        (root / "source").write_bytes(data)
        include = root / "include"
        (include / "sys").mkdir(parents=True)
        shutil.copy("vendor/src/freebsd/sys/sys/vsock.h", include / "sys")
        subprocess.run([
            os.environ.get("CLANG", "clang"), "--target=aarch64-unknown-freebsd15",
            "--sysroot=vendor/build/freebsd/image", "-fuse-ld=lld", "-static",
            "-I", str(include), "native/tests/freebsd-vsock.c", "-o", str(root / "probe"),
        ], check=True)
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        args = [
            "target/release/unkernel", "boot", "vendor/build/freebsd/freebsd32.wasm",
            "vendor/build/freebsd/freebsd.img", "--net", "none", "--snapshot",
            "--cpus", str(cpus), "--mount", f"{temp}:/mnt/rw",
            "--mount", f"{temp}:/mnt/ro:ro", "--vsock-forward", f"{port}:70000", "--timeout", "150",
        ]
        command = (
            b"/mnt/rw/probe && cp /mnt/ro/source /mnt/rw/result && "
            b"! (echo bad > /mnt/ro/forbidden) && "
            b"umount /mnt/ro && umount /mnt/rw && echo VERIFIED_MOUNTS; "
            b"shutdown -p now\n"
        )
        output = bytearray()
        with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, bufsize=0) as vm:
            try:
                for prompt, line in [(b"login:", b"root\n"), (b"root@freebsd:~ #", command),
                                     (b"READY_VSOCK", None)]:
                    while prompt not in output:
                        if not select.select([vm.stdout], [], [], 155)[0]:
                            raise TimeoutError("waiting for FreeBSD console")
                        block = os.read(vm.stdout.fileno(), 65536)
                        if not block:
                            raise RuntimeError("FreeBSD stopped before the console prompt")
                        output.extend(block)
                    if line is not None:
                        vm.stdin.write(line)
                with socket.create_connection(("127.0.0.1", port), timeout=20) as stream:
                    stream.sendall(data)
                    stream.shutdown(socket.SHUT_WR)
                    with stream.makefile("rb") as result:
                        assert result.read() == data
                rest, _ = vm.communicate(timeout=120)
                output.extend(rest)
                assert vm.returncode == 0 and b"\nVERIFIED_MOUNTS" in output
                assert (root / "result").read_bytes() == data
                assert not (root / "forbidden").exists()
            except BaseException:
                vm.terminate()
                vm.wait()
                print(output.decode(errors="replace"))
                raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cpus", type=int, default=1)
    parser.add_argument("--os", choices=["linux", "freebsd"], default="linux")
    args = parser.parse_args()
    (check_freebsd if args.os == "freebsd" else check)(args.cpus)
