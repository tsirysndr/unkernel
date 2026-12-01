# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Run the release SSH gateway against OpenSSH, SQLite and real guest machines."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import argparse
import os
from pathlib import Path
import sqlite3
import struct
import subprocess
import tempfile
import time

from api import RUNNER, Server


@contextmanager
def gateway(server, root, template, *options):
    command = [RUNNER, "ssh-server", "--listen", "127.0.0.1:0",
               "--api", server.url.removesuffix("/v1/machines"),
               "--host-key", root / "host", "--data-template", template, *options]
    with subprocess.Popen(command, stderr=subprocess.PIPE, text=True,
                          env=dict(os.environ, UNKERNEL_API_TOKEN=server.token)) as p:
        try:
            line = p.stderr.readline()
            assert line.startswith("SSH listening on "), line
            yield line.rstrip().rsplit(":", 1)[1]
        finally:
            p.terminate()


def ssh(root, port, key, command="", user="guest", options=()):
    return subprocess.run(["ssh", "-F", "/dev/null", "-T", "-p", port,
                           "-i", root / key, "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes",
                           "-o", "StrictHostKeyChecking=accept-new",
                           "-o", "HostKeyAlias=unkernel-test", "-o", f"UserKnownHostsFile={root}/known",
                           *options, user + "@127.0.0.1"], input=command, text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=190)


def check(root, template):
    db = root / "machines.sqlite"
    for key in ("alice", "bob", "charlie"):
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", root / key], check=True)
    server = Server(db)
    try:
        with gateway(server, root, template) as port:
            denied = ssh(root, port, "bob", options=("-o", "PreferredAuthentications=none"))
            assert denied.returncode and not server.call("GET"), denied.stdout
            with ThreadPoolExecutor(2) as pool:
                jobs = [pool.submit(ssh, root, port, "alice",
                                    "cat /etc/alpine-release; echo ALPINE_'READY'; exit\n", name)
                        for name in ("alice", "another")]
                for job in jobs:
                    result = job.result()
                    assert result.returncode == 0 and "ALPINE_READY" in result.stdout, result.stdout
            machine, = server.call("GET")
            assert machine["metadata"]["distro"] == "alpine"
            result = ssh(root, port, "alice", "echo original > $HOME/ssh-owner && sync && echo FILE_'WRITTEN'; exit\n")
            assert result.returncode == 0 and "FILE_WRITTEN" in result.stdout, result.stdout
            result = ssh(root, port, "bob", "test ! -e $HOME/ssh-owner && echo OTHER_'DISK'; exit\n")
            assert "OTHER_DISK" in result.stdout, result.stdout
            assert len(server.call("GET")) == 2
        with gateway(server, root, template, "--memory-mib", "4294967295") as port:
            result = ssh(root, port, "charlie")
            assert result.returncode and "resource limit reached: memory" in result.stdout, result.stdout
            assert len(server.call("GET")) == 2
        if (os.cpu_count() or 1) < 256:
            with gateway(server, root, template, "--cpus", "256") as port:
                result = ssh(root, port, "charlie")
                assert result.returncode and "resource limit reached: vCPUs" in result.stdout, result.stdout
        oversized = root / "oversized.kwsparse"
        oversized.write_bytes(struct.pack("<8sQII", b"KWSPARS1", 1 << 60, 4096, 0))
        with gateway(server, root, oversized) as port:
            result = ssh(root, port, "charlie")
            assert result.returncode and "resource limit reached: disk space" in result.stdout, result.stdout
        assert len(server.call("GET")) == 2
        with gateway(server, root, template, "--daily-seconds", "2") as port:
            result = ssh(root, port, "charlie", "sleep 10\n")
            assert result.returncode and "daily running time" in result.stdout, result.stdout
            time.sleep(3)
            result = ssh(root, port, "charlie")
            assert result.returncode and "resource limit reached: daily running time" in result.stdout, result.stdout
    finally:
        server.close()
    server = Server(db)
    try:
        with gateway(server, root, template) as port:
            result = ssh(root, port, "alice", "cat $HOME/ssh-owner; exit\n")
            assert "original" in result.stdout and result.returncode == 0, result.stdout
            assert server.call("GET", "/" + machine["id"])["state"] == "running"
            result = ssh(root, port, "charlie")
            assert result.returncode and "daily running time" in result.stdout, result.stdout
        with sqlite3.connect(db) as conn:
            assert conn.execute("SELECT COUNT(*), COUNT(DISTINCT machine_id) FROM ssh_accounts").fetchone() == (3, 3)
    finally:
        server.close()

    # Simulate the next UTC day without waiting for the host clock.
    with sqlite3.connect(db) as conn:
        row, = conn.execute("SELECT machine_id FROM ssh_accounts WHERE daily_seconds=2").fetchone()
        conn.execute("UPDATE ssh_accounts SET day=day-1 WHERE machine_id=?", (row,))
    server = Server(db)
    try:
        assert server.call("POST", f"/{row}/start")["state"] == "running"
        server.wait(f"/{row}", lambda machine: machine["state"] == "exited")
        server.call("POST", f"/{row}/start", status=429)
    finally:
        server.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data-template", type=Path, default=Path("vendor/build/disk/kwdata.kwsparse.gz"))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), args.data_template.resolve())
    print("Passed key ownership, concurrent admission, disk isolation, host capacity and daily quotas")
