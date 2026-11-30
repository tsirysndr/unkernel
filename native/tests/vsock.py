# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Run from the repo root after cargo build --release. Requires the selected guest kernel and disk."""
import argparse
import plistlib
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


def forward_ports():
    with socket.socket() as raw, socket.socket() as tcp:
        raw.bind(("127.0.0.1", 0))
        tcp.bind(("127.0.0.1", 0))
        return raw.getsockname()[1], tcp.getsockname()[1]


def check_echo(port, data):
    with socket.create_connection(("127.0.0.1", port), timeout=45) as stream:
        stream.sendall(data)
        stream.shutdown(socket.SHUT_WR)
        with stream.makefile("rb") as result:
            echoed = result.read()
        assert echoed == data, f"received {len(echoed)} of {len(data)} bytes"


def check_bsd(guest, cpus, sysroot):
    with tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        data = os.urandom(512 * 1024)
        (root / "source").write_bytes(data)
        include = root / "include"
        (include / "sys").mkdir(parents=True)
        shutil.copy(f"vendor/src/{guest}/sys/sys/vsock.h", include / "sys")
        freebsd = guest == "freebsd"
        build = Path("vendor/build") / guest
        openbsd = guest == "openbsd"
        target = "aarch64-unknown-" + ("freebsd15" if freebsd else guest)
        if sysroot is None:
            sysroot = build / {"freebsd": "image", "openbsd": "kw9p-sysroot",
                               "netbsd": "kwforward-sysroot"}[guest]
        llvm = Path(os.environ.get("LLVM_BIN", "/opt/homebrew/opt/llvm/bin"))
        clang = str(llvm / "clang") if (llvm / "clang").is_file() else "clang"
        if openbsd:
            libc, = (sysroot / "usr/lib").glob("libc.so.*")
            link = ["-nodefaultlibs", f"-Wl,-l:{libc.name}"]
        elif freebsd:
            link = ["-static"]
        else:
            link = ["-nodefaultlibs", f"-L{build / 'image/lib'}", "-lc"]
        binaries = root / "bin"
        binaries.mkdir()
        subprocess.run([
            os.environ.get("CLANG", clang), f"--target={target}",
            f"--sysroot={sysroot}", "-fuse-ld=lld", "-I", str(include),
            "native/tests/bsd-vsock.c", *link, "-o", str(binaries / "probe"),
        ], check=True)
        port, tcp_port = forward_ports()
        kernel = f"{guest}-mp32.wasm" if cpus > 1 else f"{guest}32.wasm"
        args = [
            "target/release/unkernel", "boot", str(build / kernel),
            str(build / f"{guest}.img"), "--net", "none", "--snapshot",
            "--cpus", str(cpus), "--vsock-forward", f"{port}:70000",
            "--forward", f"{tcp_port}:8031", "--timeout", "150",
        ]
        command = (
            b"/mnt/rw/bin/probe 9p && /mnt/rw/bin/probe tcp && cp /mnt/ro/source /mnt/rw/result && "
            b"! (echo bad > /mnt/ro/forbidden) && "
            b"umount /mnt/ro && umount /mnt/rw && echo VERIFIED_MOUNTS; "
            b"shutdown -p now\n"
        )
        if freebsd:
            args.extend(["--mount", f"{temp}:/mnt/rw", "--mount", f"{temp}:/mnt/ro:ro"])
            prompt = b"root@freebsd:~ #"
        else:
            # Supply the probe on a separate FFS disk. This also tests vsock without a file share.
            disk = root / "probe.img"
            if openbsd:
                subprocess.run(["vendor/build/openbsd-tools/bin/makefs", "-t", "ffs",
                                "-o", "version=2,rdroot,minfree=0,bsize=16384,fsize=2048,density=8192",
                                "-s", "4m", disk, binaries], check=True)
            else:
                subprocess.run(["vendor/build/netbsd-tools/bin/nbmakefs", "-t", "ffs", "-B", "le",
                                "-o", "version=2", "-s", "4m", disk, binaries], check=True)
            args.extend(["--data", str(disk)])
            # Older OpenBSD images used a 16-minor stride for the second disk.
            prepare = "mknod /dev/kwprobe b 4 64 && " if openbsd else ""
            device = "kwprobe" if openbsd else "ld1a"
            shutdown = "halt -p" if openbsd else "shutdown -p now"
            command = (f"{prepare}mount -r /dev/{device} /mnt && /mnt/probe && /mnt/probe tcp && umount /mnt"
                       f" && echo VERIFIED_'STREAM'; {shutdown}\n").encode()
            prompt = f"{guest}#".encode()
        output = bytearray()
        with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT, bufsize=0) as vm:
            try:
                for prompt, line in [(b"login:", b"root\n"), (prompt, command),
                                     (b"READY_VSOCK", None), (b"READY_TCP", None)]:
                    while prompt not in output:
                        if not select.select([vm.stdout], [], [], 155)[0]:
                            raise TimeoutError("waiting for guest console")
                        block = os.read(vm.stdout.fileno(), 65536)
                        if not block:
                            raise RuntimeError("guest stopped before the console prompt")
                        output.extend(block)
                    if line is not None:
                        vm.stdin.write(line)
                    else:
                        check_echo(port if prompt == b"READY_VSOCK" else tcp_port, data)
                rest, _ = vm.communicate(timeout=120)
                output.extend(rest)
                assert vm.returncode == 0
                if freebsd:
                    assert b"\nVERIFIED_MOUNTS" in output
                    assert (root / "result").read_bytes() == data
                    assert not (root / "forbidden").exists()
                else:
                    assert b"\nVERIFIED_STREAM" in output
            except BaseException:
                vm.terminate()
                vm.wait()
                print(output.decode(errors="replace"))
                raise


def check_xnu(cpus):
    """Stage the probe in a private APFS clone, preserving the original disk."""
    build = Path("vendor/build/xnu")
    with tempfile.TemporaryDirectory(dir=build) as temp:
        root = Path(temp)
        disk = root / "root.img"
        subprocess.run(["cp", "-c", build / "root-apfs.img", disk], check=True)
        shutil.copyfile(build / "root-apfs.img.uuid", root / "root.img.uuid")
        (root / "kexts.kwkc").symlink_to((build / "kexts.kwkc").resolve())
        mount = root / "mnt"
        mount.mkdir()
        info = subprocess.check_output(["hdiutil", "attach", "-plist", "-nobrowse",
                                        "-noverify", "-nomount", disk])
        devices = plistlib.loads(info)["system-entities"]
        try:
            volume = next(d["dev-entry"] for d in devices if
                          d.get("volume-kind") == "apfs" and d["dev-entry"].endswith("s1"))
            subprocess.run(["diskutil", "quiet", "mount", "-mountPoint", mount.resolve(),
                            volume], check=True)
            subprocess.run(["xcrun", "clang", "-arch", "arm64", "-mmacosx-version-min=15",
                            "-Os", "native/tests/bsd-vsock.c", "-o",
                            mount / "Users/mac/vsock-probe"], check=True)
        finally:
            subprocess.run(["hdiutil", "detach", devices[0]["dev-entry"]], check=True)
        check_xnu_forward(build, disk, cpus)


def check_xnu_forward(build, disk, cpus):
    port, tcp_port = forward_ports()
    obj = "obj-smp" if cpus > 1 else "obj"
    cmd = ["target/release/unkernel", "boot", build / obj / "RELEASE_ARM64_WASM/kernel.wasm",
           disk, "--snapshot", "--net", "none", "--cpus", str(cpus),
           "--vsock-forward", f"{port}:70000", "--forward", f"{tcp_port}:8031", "--timeout", "600"]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, bufsize=0) as vm:
        output = bytearray()

        def expect(marker):
            start = len(output)
            while marker not in output[start:]:
                chunk = os.read(vm.stdout.fileno(), 65536)
                if not chunk:
                    raise RuntimeError(f"guest stopped while waiting for {marker!r}")
                output.extend(chunk)

        try:
            expect(b"login:")
            vm.stdin.write(b"mac\n")
            expect(b"mac@unkernel")
            vm.stdin.write(b"/Users/mac/vsock-probe && /Users/mac/vsock-probe tcp && echo PROBE_'OK'; sudo -n halt\n")
            expect(b"\nREADY_VSOCK")
            data = os.urandom(512 * 1024)
            check_echo(port, data)
            expect(b"\nREADY_TCP")
            check_echo(tcp_port, data)
            rest, _ = vm.communicate(timeout=120)
            output.extend(rest)
            assert b"\nPROBE_OK" in output and vm.returncode == 0
        except BaseException:
            if vm.poll() is None:
                vm.terminate()
            vm.wait()
            print(output.decode(errors="replace"))
            raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cpus", type=int, default=1)
    parser.add_argument("--os", choices=["linux", "freebsd", "netbsd", "openbsd", "xnu"], default="linux")
    parser.add_argument("--sysroot", type=Path, help="BSD cross-compilation sysroot with development headers and libraries")
    args = parser.parse_args()
    if args.os == "linux":
        check(args.cpus)
    elif args.os == "xnu":
        check_xnu(args.cpus)
    else:
        check_bsd(args.os, args.cpus, args.sysroot)
