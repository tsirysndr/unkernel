# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise joining a live SSH gateway, durable placement and worker outages."""
from contextlib import closing
import argparse
import json
import os
import secrets
import socket
import sqlite3
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import tempfile
import urllib.error
import urllib.request

from api import RUNNER, Server
from ssh import gateway, ssh


def admin(addr, token, path="cluster", paused=None, expected=200):
    req = urllib.request.Request("http://" + addr + "/v1/admin/" + path,
        headers={"Content-Type": "application/json", "Authorization": "Bearer " + token},
        method="GET" if paused is None else "PUT",
        data=None if paused is None else json.dumps({"paused": paused}).encode())
    try:
        reply = urllib.request.urlopen(req, timeout=5)
    except urllib.error.HTTPError as error:
        reply = error
    with reply:
        assert reply.status == expected, (reply.status, expected)
        return json.load(reply) if expected == 200 else None


def login(root, port, key):
    result = ssh(root, port, key, "echo HELLO_'CLUSTER'; exit\n")
    assert result.returncode == 0 and "HELLO_CLUSTER" in result.stdout, result.stdout


def check(root, template):
    primary = Server(root / "primary.sqlite")
    worker = Server(root / "worker.sqlite")
    try:
        for key in ("alice", "bob", "charlie", "dana", "erin", "paused"):
            subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", root / key], check=True)
        with gateway(primary, root, template) as port:
            login(root, port, "alice")
            args = [RUNNER, "join", worker.url.removesuffix("/v1/machines"), "--config", root / "gateway.toml"]
            env = dict(os.environ, UNKERNEL_API_TOKEN=primary.token, UNKERNEL_WORKER_TOKEN=worker.token)
            subprocess.run([*args, "--weight", "2"], env=env, check=True)
            subprocess.run(args, env=env, check=True)
            login(root, port, "bob")
            assert len(primary.call("GET")) == len(worker.call("GET")) == 1
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            coord = f"127.0.0.1:{sock.getsockname()[1]}"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            admin_addr = f"127.0.0.1:{sock.getsockname()[1]}"
        admin_token = secrets.token_hex(32)
        secret = secrets.token_hex(32)
        edge = root / "edge"
        edge.mkdir()
        with gateway(primary, root, template, "--admin-listen", admin_addr, "--coordinator-listen", coord, "--shells-per-minute", "3", "--new-machines-per-hour", "3", cluster_token=secret, admin_token=admin_token) as port, gateway(
                primary, edge, template, "--coordinator", "http://" + coord, "--host-key", root / "host", cluster_token=secret) as edge_port:
            for credential in (secret, worker.token, primary.token):
                admin(admin_addr, credential, expected=401)
                admin(admin_addr, credential, "registrations", True, expected=401)
            snapshot = admin(admin_addr, admin_token)
            assert {w["slot"] == "primary": w["weight"] for w in snapshot["workers"]} == {True: 1, False: 2}
            assert snapshot["registered"] == 2 and len(snapshot["workers"]) == 2
            assert all(t not in json.dumps(snapshot) for t in (secret, worker.token, primary.token, admin_token))
            fp = snapshot["placements"][0]["fingerprint"]
            assert [p["fingerprint"] for p in admin(admin_addr, admin_token, "cluster?fingerprint="+fp)["placements"]] == [fp]
            admin(admin_addr, admin_token, "registrations", True, expected=204)
            login(root, edge_port, "alice")
            assert "new registrations paused" in ssh(root, edge_port, "paused").stdout
            assert any(e["reason"]=="registrations_paused" for e in admin(admin_addr, admin_token)["events"])
            with urllib.request.urlopen("http://"+admin_addr+"/") as page:
                assert page.url.endswith("/cluster") and b"/ui/app.js" in page.read()
            admin(admin_addr, admin_token, "registrations", False, expected=204)
            req = urllib.request.Request("http://" + coord + "/v1/cluster/place", data=b'"abc"',
                                         headers={"Content-Type": "application/json", "Authorization": "Bearer wrong"})
            try:
                urllib.request.urlopen(req, timeout=5)
                raise AssertionError("coordinator accepted an invalid token")
            except urllib.error.HTTPError as error:
                assert error.code == 401
            with ThreadPoolExecutor(2) as pool:
                jobs = [pool.submit(ssh, root, target, "bob", "echo EDGE_'READY'; exit\n") for target in (port, edge_port)]
                for job in jobs:
                    result = job.result()
                    assert result.returncode == 0 and "EDGE_READY" in result.stdout, result.stdout
            assert len(worker.call("GET")) == 1
            # Previous sessions used the default bucket; exercise a new identity below.
            assert not (edge / "gateway.sqlite").exists()
            worker.close()
            assert "worker is unavailable" in ssh(root, port, "bob").stdout
            with ThreadPoolExecutor(2) as pool:
                jobs = [pool.submit(ssh, root, target, "charlie", "echo NEW_'READY'; exit\n") for target in (port, edge_port)]
                for job in jobs:
                    result = job.result()
                    assert result.returncode == 0 and "NEW_READY" in result.stdout, result.stdout
            assert len(primary.call("GET")) == 2
            login(root, port, "charlie")
            assert "shell rate limit reached" in ssh(root, edge_port, "charlie").stdout
            with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
                assert db.execute("select count(*) from ssh_placements").fetchone() == (3,)

                assert db.execute("select count(*) from ssh_registrations").fetchone() == (3,)
            for target in (port, edge_port):
                denied = ssh(root, target, "dana")
                assert denied.returncode and "new machine registrations per hour" in denied.stdout
            assert len(primary.call("GET")) == 2
        # Age the rolling window and restart. Two different keys race for one slot.
        with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
            db.execute("update ssh_registrations set admitted_at=unixepoch()-3601")
        with gateway(primary, root, template, "--coordinator-listen", coord, "--new-machines-per-hour", "1",
                     "--max-registered-machines", "4", cluster_token=secret) as port, gateway(
                primary, edge, template, "--coordinator", "http://" + coord, "--host-key", root / "host", cluster_token=secret) as edge_port:
            with ThreadPoolExecutor(2) as pool:
                jobs = [pool.submit(ssh, root, target, key, "echo ADMIT_'OK'; exit\n")
                        for target, key in [(port, "dana"), (edge_port, "erin")]]
                results = [job.result() for job in jobs]
            assert sum(r.returncode == 0 and "ADMIT_OK" in r.stdout for r in results) == 1, [r.stdout for r in results]
            assert sum(r.returncode != 0 and "new machine registrations per hour" in r.stdout for r in results) == 1
            loser = "dana" if results[0].returncode else "erin"
            assert len(primary.call("GET")) == 3
            with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
                assert db.execute("select count(*) from ssh_placements").fetchone() == (4,)
                assert db.execute("select count(*) from ssh_registrations").fetchone() == (4,)
                db.execute("update ssh_registrations set admitted_at=unixepoch()-3601")
            denied = ssh(root, edge_port, loser)
            assert denied.returncode and "registered machine limit" in denied.stdout
            login(root, edge_port, "alice")
        # A pin to the offline worker must neither place a new guest on the
        # primary nor reconnect a key to a guest that lives on the primary.
        with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
            worker_id, = db.execute("SELECT identity FROM ssh_workers WHERE slot != 'primary'").fetchone()
        with gateway(primary, root, template, "--guest-worker", f"alpine={worker_id}") as port:
            assert "worker is unavailable" in ssh(root, port, "paused").stdout
            assert ssh(root, port, "alice").returncode != 0
            assert len(primary.call("GET")) == 3
        with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
            primary_id, = db.execute("SELECT identity FROM ssh_workers WHERE slot='primary'").fetchone()
        with gateway(primary, root, template, "--guest-worker", f"alpine={worker_id}",
                     "--guest-worker", f"alpine={primary_id}") as port:
            login(root, port, "paused")
            login(root, port, "alice")
            assert len(primary.call("GET")) == 4
        # A disconnected gateway must not fall back to its own machine database.
        with gateway(primary, edge, template, "--coordinator", "http://" + coord,
                     "--host-key", root / "host", cluster_token=secret) as edge_port:
            assert ssh(root, edge_port, "alice").returncode != 0
            assert not (edge / "gateway.sqlite").exists()
    finally:
        if worker.p.poll() is None:
            worker.close()
        primary.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--data-template", type=Path, default=Path("vendor/build/disk/kwdata.kwsparse.gz"))
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(Path(tmp), args.data_template.resolve())
    print("Passed SSH worker join, placement, reconnect and outage checks")
