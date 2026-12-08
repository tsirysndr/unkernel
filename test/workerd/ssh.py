#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Boot two sandboxes through a local coordinator and SSH gateway."""
import json
import os
import secrets
import select
import socket
import subprocess
import tempfile
import time
from contextlib import ExitStack, contextmanager
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[2]
GUEST = os.environ.get("UNKERNEL_TEST_DISTRO", "alpine")
GATEWAY = ROOT / "target/release/unkernel-gateway"


def port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


@contextmanager
def process(command, **options):
    proc = subprocess.Popen(command, **options)
    try:
        yield proc
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait()


def ready(port_number, proc):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and proc.poll() is None:
        try:
            with socket.create_connection(("127.0.0.1", port_number), timeout=0.2):
                return
        except OSError:
            time.sleep(0.1)
    raise RuntimeError(f"listener {port_number} failed to start")


def shell(key, ssh_port, command, expected):
    args = ["ssh", "-F", "/dev/null", "-tt", "-i", key, "-p", str(ssh_port),
            "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none",
            "-o", "StrictHostKeyChecking=accept-new", "-o", f"UserKnownHostsFile={key.parent}/known",
            f"{GUEST}@127.0.0.1"]
    with process(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as ssh:
        output = b""
        deadline = time.monotonic() + 90
        sent = False
        while time.monotonic() < deadline and ssh.poll() is None:
            if not select.select([ssh.stdout], [], [], 1)[0]:
                continue
            chunk = os.read(ssh.stdout.fileno(), 65536)
            if not chunk:
                break
            output += chunk
            if not sent and ("⇒".encode() in output or b"$ " in output or b"# " in output):
                ssh.stdin.write(command.encode() + b"\r")
                ssh.stdin.flush()
                sent = True
            if expected in output:
                return
        raise RuntimeError(f"missing shell result {expected!r}: {output[-1000:]!r}")


def main():
    with tempfile.TemporaryDirectory() as directory, ExitStack() as services:
        temp = Path(directory)
        api, ssh_port = port(), port()
        origin = f"http://127.0.0.1:{api}"
        cpus = int(os.environ.get("UNKERNEL_WORKERD_CPUS", "1"))
        config = temp / "gateway.toml"
        config.write_text(f'listen = "127.0.0.1:{ssh_port}"\napi = "{origin}"\n'
                          f'host-key = "{temp}/host"\ngateway-database = "{temp}/gateway.sqlite"\n'
                          f'guest = "{GUEST}"\ncpus = {cpus}\nnetwork = false\nmemory-mib = 512\n')
        env = {**os.environ, "UNKERNEL_API_TOKEN": secrets.token_hex(32), "UNKERNEL_WORKERD_DIR": directory}
        keys = [temp / "owner", temp / "neighbor"]
        for key in keys:
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
        command = [ROOT / "native/examples/workerd/serve.sh", f"--socket-addr=api=127.0.0.1:{api}"]
        worker = services.enter_context(process(command, env=env))
        ready(api, worker)
        try:
            urlopen(origin + "/v1/ssh-node", timeout=5)
        except HTTPError as error:
            assert error.code == 401
        else:
            raise AssertionError("worker accepted an unauthenticated request")
        subprocess.run([GATEWAY, "join", "--config", config, origin], env=env, check=True)
        gateway = services.enter_context(process([GATEWAY, "ssh-server", "--config", config], env=env))
        ready(ssh_port, gateway)
        if cpus > 1:
            shell(keys[0], ssh_port, 'printf "online-%s/%s\\n" "$(cat /sys/devices/system/cpu/online)" "$(nproc)"',
                  f"online-0-{cpus - 1}/{cpus}\r\n".encode())
        shell(keys[0], ssh_port, "echo disk-''marker > ~/state-check; sync; cat ~/state-check", b"disk-marker\r\n")
        auth = {"Authorization": "Bearer " + env["UNKERNEL_API_TOKEN"]}
        with urlopen(Request(origin + "/v1/ssh-node", headers=auth), timeout=5) as report:
            owner, = json.load(report)["keys"]
        with urlopen(Request(origin + "/v1/ssh-machines/" + owner, headers=auth), timeout=5) as report:
            machine = json.load(report)
        assert machine["name"].startswith(GUEST + "-")
        subprocess.run(["bun", ROOT / "test/workerd/dashboard.ts", origin, machine["id"]], env=env, check=True)
        shell(keys[1], ssh_port, "test ! -e ~/state-check && echo separate-''disk", b"separate-disk\r\n")
        worker.kill()
        worker.wait()
        worker = services.enter_context(process(command, env=env))
        ready(api, worker)
        shell(keys[0], ssh_port, "cat ~/state-check", b"disk-marker\r\n")
        print("PASS: coordinator admission, SSH, separate owner disks and restart persistence")


if __name__ == "__main__":
    main()
