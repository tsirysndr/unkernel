# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise Linux process, PTY, HTTP and online loopback clients on a release build."""
from contextlib import ExitStack
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time


def stop(process):
    if process.poll() is None:
        process.terminate()
    process.wait(timeout=15)


def main():
    runner = "target/release/unkernel"
    with ExitStack() as stack:
        root = Path(stack.enter_context(tempfile.TemporaryDirectory()))
        control = root / "vm.sock"
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        log = stack.enter_context(tempfile.TemporaryFile())
        vm = subprocess.Popen(
            [runner, "boot", "--snapshot", "--control", control, "--net", "user",
             "--forward-loopback", f"{port}:8031", "--timeout", "120"],
            stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        stack.callback(stop, vm)
        prefix = [runner, "exec", "--socket", control]

        def run(*args, stdin=b""):
            return subprocess.run([*prefix, *args], input=stdin, capture_output=True, timeout=15)

        def server(*args):
            process = subprocess.Popen([*prefix, *args], stdin=subprocess.DEVNULL,
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            stack.callback(stop, process)
            return process

        try:
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline and vm.poll() is None:
                if control.exists() and run("--", "true").returncode == 0:
                    break
                time.sleep(0.2)
            else:
                raise RuntimeError("kwtty did not become ready")

            data = os.urandom(512 * 1024)
            result = run("--", "sh", "-c", "cat; echo diagnostic >&2; exit 37", stdin=data)
            assert result.returncode == 37 and result.stdout == data and result.stderr == b"diagnostic\n"
            assert run("--cwd", "/tmp", "--", "pwd").stdout == b"/tmp\n"

            named = server("--session", "shell", "--", "sh", "-c", "echo attached; sleep 2; exit 9")
            assert b"attached" in named.stdout.readline()
            attached = run("--attach", "shell")
            assert attached.returncode == 9 and b"attached" in attached.stdout

            responder = (b"#!/bin/sh\n"
                         b"while IFS= read -r line; do [ \"$line\" = \"$(printf '\\r')\" ] && break; done\n"
                         b"printf 'HTTP/1.0 200 OK\\r\\nContent-Length: 7\\r\\n\\r\\ncontent'\n")
            assert run("--", "sh", "-c", "cat >/tmp/http-test && chmod 755 /tmp/http-test",
                       stdin=responder).returncode == 0
            server("--", "busybox", "nc", "-lk", "-s", "127.0.0.1", "-p", "8031", "-e", "/tmp/http-test")
            for _ in range(50):
                result = subprocess.run([runner, "fetch", "--socket", control, "http://guest:8031/"],
                                        capture_output=True, timeout=10)
                if result.returncode == 0:
                    break
                time.sleep(0.1)
            assert result.stdout == b"content", result.stderr
            with socket.create_connection(("127.0.0.1", port), timeout=10) as client:
                client.sendall(b"GET / HTTP/1.0\r\n\r\n")
                client.shutdown(socket.SHUT_WR)
                with client.makefile("rb") as stream:
                    assert stream.read().endswith(b"content")
            stop(vm)
            assert not control.exists()
        except BaseException:
            log.seek(0)
            print(log.read().decode(errors="replace"))
            raise


if __name__ == "__main__":
    main()
