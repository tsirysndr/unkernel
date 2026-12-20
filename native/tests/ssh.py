# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Run the release SSH gateway against OpenSSH, SQLite and real guest machines."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
import argparse
import json
import os
from pathlib import Path
import sqlite3
import socket
import threading
import struct
import subprocess
from unittest.mock import patch
import tempfile
import time

from api import RUNNER, Server


@contextmanager
def gateway(server, root, template, *options, cluster_token=None, admin_token=None):
    config = root / "gateway.toml"
    config.write_text(
        f'api = {json.dumps(server.url.removesuffix("/v1/machines"))}\n'
        f'data-template = {json.dumps(str(template))}\n'
        'gateway-database = "gateway.sqlite"\nhost-key = "host"\n'
        'listen = "127.0.0.1:2222"\n'
    )
    command = [RUNNER, "ssh-server", "--config", config, "--listen", "127.0.0.1:0", *options]
    env = dict(os.environ, UNKERNEL_API_TOKEN=server.token)
    if cluster_token is not None:
        env["UNKERNEL_CLUSTER_TOKEN"] = cluster_token
    if admin_token is not None:
        env["UNKERNEL_ADMIN_TOKEN"] = admin_token
    with subprocess.Popen(command, stderr=subprocess.PIPE, text=True, env=env) as p:
        reader = None
        try:
            line = p.stderr.readline()
            while "cluster coordinator listening" in line or line.startswith("Cluster dashboard listening on "):
                line = p.stderr.readline()
            assert line.startswith("SSH listening on "), line

            def capture():
                with (root / "gateway.log").open("a") as log:
                    for entry in p.stderr:
                        log.write(entry)

            reader = threading.Thread(target=capture)
            reader.start()
            yield line.rstrip().rsplit(":", 1)[1]
        finally:
            p.terminate()
            p.wait(timeout=10)
            if reader:
                reader.join()


def ssh(root, port, key, command="", user="guest", options=(), remote_command=()):
    return subprocess.run(["ssh", "-F", "/dev/null", "-T", "-p", port,
                           "-i", root / key, "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes",
                           "-o", "StrictHostKeyChecking=accept-new",
                           "-o", "HostKeyAlias=unkernel-test", "-o", f"UserKnownHostsFile={root}/known",
                           *options, user + "@127.0.0.1", *remote_command], input=command, text=True,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=190)


def check_preauth(server, root, template):
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        extra = probe.getsockname()[1]
    with gateway(server, root, template, "--max-unauthenticated", "1",
                 "--auth-timeout-seconds", "3", "--guest-listen", f"netbsd=127.0.0.1:{extra}") as port:
        def connect(port):
            return socket.create_connection(("127.0.0.1", port), timeout=7)

        with connect(port) as idle:
            assert idle.recv(256).startswith(b"SSH-")
            with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
                bucket = "SELECT next_ms FROM ssh_rate_limits WHERE scope='ip'"
                before = db.execute(bucket).fetchone()
                assert before is not None
                with connect(extra) as overflow:
                    assert overflow.recv(256) == b""
                assert db.execute(bucket).fetchone() == before
            assert idle.recv(256) == b""  # Absolute pre-auth deadline.
        # Hold an authenticated SSH session open without provisioning a guest.
        control = root / "ctl"
        cmd = ["ssh", "-F", "/dev/null", "-MN", "-S", str(control), "-p", port,
               "-i", str(root / "alice"), "-o", "IdentitiesOnly=yes", "-o", "BatchMode=yes",
               "-o", "StrictHostKeyChecking=accept-new", "-o", f"UserKnownHostsFile={root}/known",
               "guest@127.0.0.1"]
        proc = subprocess.Popen(cmd, stderr=subprocess.PIPE)
        try:
            for _ in range(100):
                if control.exists() or proc.poll() is not None:
                    break
                time.sleep(0.05)
            assert control.exists(), "authenticated control socket did not open"
            with connect(extra) as other:
                assert other.recv(256).startswith(b"SSH-")
                assert other.recv(256) == b""
            assert proc.poll() is None, "pre-auth timeout closed an authenticated session"
        finally:
            proc.terminate()
            proc.wait(timeout=10)


    message = "Gateway busy. Please reconnect later."
    with gateway(server, root, template, "--max-unauthenticated", "1",
                 "--unavailable-message", message) as port:
        with connect(port) as idle:
            assert idle.recv(256).startswith(b"SSH-")
            refused = ssh(root, port, "alice")
            assert refused.returncode == 255 and message in refused.stdout, refused.stdout


def check(root, template):
    db = root / "machines.sqlite"
    for key in ("alice", "bob", "charlie"):
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", root / key], check=True)
    server = Server(db)
    try:
        welcome = "Have feedback or a request? Join us on Discord: https://discord.gg/4rekw95cNX"
        with gateway(server, root, template, "--welcome-message", welcome) as port:
            denied = ssh(root, port, "bob", options=("-o", "PreferredAuthentications=none"))
            assert denied.returncode and not server.call("GET"), denied.stdout
            with ThreadPoolExecutor(2) as pool:
                jobs = [pool.submit(ssh, root, port, "alice",
                                    "cat /etc/alpine-release; echo ALPINE_'READY'; exit\n", name)
                        for name in ("alice", "another")]
                for job in jobs:
                    result = job.result()
                    assert result.returncode == 0 and "ALPINE_READY" in result.stdout, result.stdout
                    assert f"\n{welcome}\n\n" in result.stdout, result.stdout
                    assert result.stdout.count(welcome) == 1 and result.stdout.index(welcome) < result.stdout.index("ALPINE_READY")
            machine, = server.call("GET")
            assert machine["metadata"]["distro"] == "alpine"
            result = ssh(root, port, "alice", "echo original > $HOME/ssh-owner && sync && echo FILE_'WRITTEN'; exit\n")
            assert result.returncode == 0 and "FILE_WRITTEN" in result.stdout, result.stdout
            launched = ssh(root, port, "alice",
                           "setsid /run/kw-lower/bin/busybox nc -l -s 127.0.0.1 -p 18080 "
                           "-e /bin/cat </dev/null >/dev/null 2>&1 & sleep 1; exit\n")
            assert launched.returncode == 0, launched.stdout
            forwarded = ssh(root, port, "alice", "LOOPBACK_OK\n", options=("-W", "localhost:18080"))
            assert forwarded.returncode == 0 and "LOOPBACK_OK" in forwarded.stdout, forwarded.stdout
            refused = ssh(root, port, "alice", options=("-W", "192.0.2.1:18080"))
            assert refused.returncode != 0, refused.stdout
            result = ssh(root, port, "bob", "test ! -e $HOME/ssh-owner && echo OTHER_'DISK'; exit\n")
            assert "OTHER_DISK" in result.stdout, result.stdout
            assert len(server.call("GET")) == 2
        with gateway(server, root, template, "--memory-mib", "4294967295") as port:
            result = ssh(root, port, "charlie")
            assert result.returncode and "resource limit reached: memory" in result.stdout, result.stdout
            assert len(server.call("GET")) == 2
        invite = "https://discord.gg/4rekw95cNX"
        notice = f"All guest slots are busy. Request more resources at {invite}."
        with gateway(server, root, template, "--memory-mib", "4294967295",
                     "--capacity-message", notice) as port:
            result = ssh(root, port, "charlie")
            assert result.returncode == 1 and f"unkernel: {notice}" in result.stdout, result.stdout
            with patch.dict(os.environ, TERM="xterm-256color"):
                result = ssh(root, port, "charlie", options=("-tt",))
            assert result.returncode == 1 and f"\033[38;5;50m{invite}\033[39m." in result.stdout, result.stdout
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
        with closing(sqlite3.connect(db)) as conn, conn:
            assert conn.execute("SELECT COUNT(*), COUNT(DISTINCT machine_id) FROM ssh_accounts").fetchone() == (3, 3)
    finally:
        server.close()

    # Simulate the next UTC day without waiting for the host clock.
    with closing(sqlite3.connect(db)) as conn, conn:
        row, = conn.execute("SELECT machine_id FROM ssh_accounts WHERE daily_seconds=2").fetchone()
        conn.execute("UPDATE ssh_accounts SET day=day-1 WHERE machine_id=?", (row,))
    server = Server(db)
    try:
        assert server.call("POST", f"/{row}/start")["state"] == "running"
        server.wait(f"/{row}", lambda machine: machine["state"] == "exited")
        server.call("POST", f"/{row}/start", status=429)
    finally:
        server.close()

def check_gateway(root, template):
    server = Server(root / "rate-test.sqlite")
    try:
        limits = ("--shells-per-minute", "1")
        # A separate gateway database starts with full buckets.
        isolated = root / "rate"
        isolated.mkdir()
        for name in ("alice", "bob"):
            (isolated / name).symlink_to(root / name)
        with gateway(server, isolated, template, *limits) as port:
            probe = ssh(isolated, port, "alice", remote_command=("exit",))
            assert probe.returncode == 0, probe.stdout
            refused = ssh(isolated, port, "alice", remote_command=("exit 0",))
            assert refused.returncode == 255 and "exec request failed" in refused.stdout
            with closing(sqlite3.connect(isolated / "gateway.sqlite")) as db, db:
                assert db.execute("SELECT COUNT(*) FROM ssh_placements").fetchone() == (0,)
                # Simulate a burst of reconnecting control clients for Alice's key.
                db.execute("""INSERT INTO ssh_rate_limits(scope,subject,next_ms)
                              SELECT 'key', fingerprint, CAST(unixepoch('subsec')*1000 AS INTEGER)+60000
                              FROM ssh_events WHERE event='authenticated' LIMIT 1""")
            with ThreadPoolExecutor(2) as pool:
                attempts = list(pool.map(lambda _: ssh(isolated, port, "alice", "echo PRIVATE_'OUTPUT'; exit\n"), range(2)))
            assert sorted(r.returncode for r in attempts) == [0, 1]
            assert any("shell rate limit reached" in r.stdout for r in attempts)
        with gateway(server, isolated, template, *limits) as port:
            assert "shell rate limit reached" in ssh(isolated, port, "alice").stdout
            other = ssh(isolated, port, "bob", "exit\n")
            assert other.returncode == 0, other.stdout
        with closing(sqlite3.connect(isolated / "gateway.sqlite")) as db, db:
            events = db.execute("SELECT event,reason,fingerprint,machine_id FROM ssh_events").fetchall()
            assert any(r[:2] == ("rate_limited", "public_key") and r[2] for r in events)
            assert any(r[0] == "shell_opened" and r[2] and r[3] for r in events)
        log = (isolated / "gateway.log").read_text()
        assert "rate_limited" in log and "machine_assigned" in log
        assert server.token not in log and "PRIVATE_OUTPUT" not in log
        preauth = root / "preauth"
        preauth.mkdir()
        (preauth / "alice").symlink_to(root / "alice")
        check_preauth(server, preauth, template)
        ip = root / "ip"
        ip.mkdir()
        with gateway(server, ip, template, "--connections-per-minute", "1") as port:
            with socket.create_connection(("127.0.0.1", port), timeout=5) as conn:
                assert conn.recv(256).startswith(b"SSH-")
            with socket.create_connection(("127.0.0.1", port), timeout=5) as conn:
                assert conn.recv(256) == b""
            # Expire the consumed token and confirm that connections work again.
            with closing(sqlite3.connect(ip / "gateway.sqlite")) as db, db:
                assert db.execute("SELECT COUNT(*) FROM ssh_events WHERE reason='peer_ip'").fetchone() == (1,)
                db.execute("UPDATE ssh_rate_limits SET next_ms=0 WHERE scope='ip'")
            with socket.create_connection(("127.0.0.1", port), timeout=5) as conn:
                assert conn.recv(256).startswith(b"SSH-")
    finally:
        server.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data-template", type=Path, default=Path("vendor/build/disk/kwdata.kwsparse.gz"))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), args.data_template.resolve())
        check_gateway(Path(tmp), args.data_template.resolve())
    print("Passed SSH ownership, disk isolation, quotas, tracing and persistent IP/key rate limits")
