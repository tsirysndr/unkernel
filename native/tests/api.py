# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise the release HTTP server, its SQLite registry and a real Linux guest."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

RUNNER = Path("target/release/unkernel").resolve()


class Server:
    def __init__(self, db, token=None, cwd=None):
        env = dict(os.environ)
        env.pop("UNKERNEL_API_TOKEN", None)
        if token:
            env["UNKERNEL_API_TOKEN"] = token
        self.p = subprocess.Popen([RUNNER, "serve", "--database", db, "--listen", "127.0.0.1:0"],
                                  stderr=subprocess.PIPE, env=env, cwd=cwd, text=True)
        if token is None:
            line = self.p.stderr.readline()
            match = re.fullmatch(r"Generated API token: ([0-9a-f]{64})\n", line)
            assert match, line
            token = match[1]
        self.token = token
        line = self.p.stderr.readline()
        assert line.startswith("Machine API listening on http://127.0.0.1:"), line
        self.url = line.split()[-1] + "/v1/machines"

    def call(self, method, path="", body=None, status=200, token=None, timeout=12):
        headers = {"Authorization": "Bearer " + (self.token if token is None else token)}
        if isinstance(body, dict):
            headers["Content-Type"] = "application/json"
            body = json.dumps(body).encode()
        req = urllib.request.Request(self.url + path, data=body, headers=headers, method=method)
        try:
            response = urllib.request.urlopen(req, timeout=timeout)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            data = response.read()
            assert response.status == status, (method, path, response.status, data)
            return json.loads(data) if response.headers.get_content_type() == "application/json" else data

    def wait(self, path, predicate, timeout=90):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            value = self.call("GET", path)
            if predicate(value):
                return value
            time.sleep(0.1)
        raise AssertionError(("timeout", path, str(value)[-1024:]))

    def close(self, crash=False):
        if self.p.poll() is None:
            self.p.kill() if crash else self.p.terminate()
        self.p.wait(timeout=15)
        self.p.stderr.close()


def test(root):
    db = root / "api.sqlite3"
    checkpoint = root / "saved.kw"
    server = Server(db)
    try:
        base = server.url.removesuffix("/v1/machines")
        with urllib.request.urlopen(base + "/", timeout=5) as response:
            page = response.read()
            assert b'/ui/app.js' in page and b'/favicon.svg' in page
            assert server.token.encode() not in page
        server.call("GET", token="wrong", status=401)
        server.call("POST", body={"command": "serve"}, status=400)
        server.call("POST", body={"args": ["--bad-option"]}, status=400)
        other = subprocess.run([RUNNER, "serve", "--database", db, "--listen", "127.0.0.1:0"],
                               capture_output=True, timeout=5)
        assert other.returncode and b"another server owns" in other.stderr
        custom = {"command": "run", "args": ["example.wasm", "--disk", "base.img:ro",
                  "--disk", "data.img", "--cpus", "2", "--mem", "512", "--jit",
                  "--mount", "/tmp:/mnt:ro", "--net", "user", "--forward", "8123:80"]}
        saved = "/" + str(server.call("POST", body=custom, status=201)["id"])
        assert server.call("GET", saved + "/config")["args"] == custom["args"]
        server.call("DELETE", saved, status=204)
        spec = {"options": {"distro": "none", "save": str(checkpoint)}}
        machine = "/" + str(server.call("POST", body=spec, status=201)["id"])
        assert server.call("GET", machine + "/config")["args"] == ["--distro=none", "--save=" + str(checkpoint)]
        # A console attached before launch sleeps until the first run begins.
        with ThreadPoolExecutor(max_workers=1) as pool:
            initial = pool.submit(server.call, "GET", machine + "/logs?follow=true&run=0&offset=0")
            time.sleep(0.15)
            assert not initial.done()
            assert server.call("POST", machine + "/start")["state"] == "running"
            initial.result(timeout=5)
        server.call("POST", machine + "/start", status=409)
        server.call("DELETE", machine, status=409)
        server.wait(machine + "/logs", lambda b: b"unkernel base shell" in b)
        server.call("POST", machine + "/stdin", b"marker=across; echo HELLO_'API'\n")
        server.wait(machine + "/logs", lambda b: b"\nHELLO_API" in b)
        server.call("POST", machine + "/pause")
        server.call("POST", machine + "/pause", status=409)
        server.call("POST", machine + "/resume")
        server.call("POST", machine + "/checkpoint")
        server.wait(machine + "/logs", lambda b: b"Saved guest checkpoint" in b)
        server.call("POST", machine + "/stop")
        server.wait(machine, lambda s: s["state"] == "exited")
        request = urllib.request.Request(server.url + machine + "/logs",
                                         headers={"Authorization": "Bearer " + server.token})
        with urllib.request.urlopen(request, timeout=5) as response:
            output = response.read()
            generation = response.headers["x-log-run"]
            end = int(response.headers["x-log-offset"]) + len(output)
        assert output and generation
        assert server.call("GET", machine + f"/logs?run={generation}&offset={end}") == b""
        assert server.call("GET", machine + f"/logs?run={generation}&offset={end-20}") == output[-20:]
        server.call("PUT", machine, {"args": ["--distro", "none", "--restore", str(checkpoint)]})
    finally:
        server.close()

    token = secrets.token_hex(32)
    server = Server(db, token, cwd=root)
    try:
        assert server.call("GET")[0]["id"] == machine[1:]
        server.call("POST", machine + "/start")
        server.call("POST", machine + "/stdin", b'test "$marker" = across && echo RESTORE_\'OK\'\n')
        server.wait(machine + "/logs", lambda b: b"\nRESTORE_OK" in b)
        server.call("POST", machine + "/restart")
        server.wait(machine, lambda s: s["state"] == "running")
        server.call("POST", machine + "/pause")
    finally:
        server.close(crash=True)

    with closing(sqlite3.connect(db)) as connection, connection:
        row_id, = connection.execute("SELECT row_id FROM machine_ids WHERE public_id=?", (machine[1:],)).fetchone()
    lock = Path(str(db) + ".workers") / str(row_id)
    with lock.open("rb") as fd:
        deadline = time.monotonic() + 10
        while True:
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                break
            except BlockingIOError:
                if time.monotonic() > deadline:
                    raise
                time.sleep(0.1)
    server = Server(db)
    try:
        assert server.call("GET", machine)["state"] == "interrupted"
        server.call("DELETE", machine, status=204)
        assert not server.call("GET")
        assert checkpoint.is_file()
    finally:
        server.close()
    assert db.stat().st_mode & 0o777 == 0o600
    with closing(sqlite3.connect(db)) as connection, connection:
        assert connection.execute("select count(*) from machines").fetchone() == (0,)


def test_inventory(root):
    db = root / "legacy.sqlite3"
    image = root / "base.img"
    image.write_bytes(bytes(8192))
    spec = {"command":"boot", "args":["--os", "freebsd", "--data", str(image)], "cwd": str(root)}
    with closing(sqlite3.connect(db)) as connection, connection:
        connection.execute("CREATE TABLE machines(id INTEGER PRIMARY KEY AUTOINCREMENT, spec TEXT NOT NULL, state TEXT NOT NULL, exit_code INTEGER)")
        connection.execute("INSERT INTO machines(spec,state) VALUES(?, 'created')", (json.dumps(spec),))
    db.chmod(0o600)
    server = Server(db)
    try:
        old = server.call("GET", "/1")
        assert re.fullmatch(r"[a-z]+_[a-z]+", old["name"])
        assert re.fullmatch(r"[0-9a-f]{64}", old["id"])
        assert server.call("GET", "/" + old["id"][:12]) == old
        assert server.call("GET", "/" + old["name"]) == old
        meta = old["metadata"]
        assert (meta["os"], meta["memory_mib"], meta["cpus"]) == ("FreeBSD", 1024, 1)
        assert meta["disks"] == [{"name":"freebsd.img","bytes":None},{"name":"base.img","bytes":8192}]
        with ThreadPoolExecutor(max_workers=4) as pool:
            new = list(pool.map(lambda _: server.call("POST", body={}, status=201), range(12)))
        assert len({m["name"] for m in [old,*new]}) == 13
        assert new[0]["metadata"]["distro"] == "alpine"
        run = server.call("PUT", "/1", {"command":"run", "cwd":str(root),
                          "args":["guest.wasm", "--mem=512", "--cpus", "3", "--disk=base.img:ro",
                                  "--disk", "https://host.test/disk.raw?signature=secret"]})
        assert run["name"] == old["name"]
        assert run["metadata"] == {"os":None, "distro":None, "memory_mib":512, "cpus":3,
                                  "disks":[{"name":"base.img","bytes":8192},{"name":"disk.raw","bytes":None}]}
    finally:
        server.close()
    server = Server(db)
    try:
        assert {m["id"]: m["name"] for m in server.call("GET")} == {m["id"]: m["name"] for m in [old,*new]}
    finally:
        server.close()

    # Force a shared prefix and an all-digit short ID to exercise both lookups.
    fixtures = ["abc0" + "0" * 60, "abc1" + "1" * 60, "000000000123" + "f" * 52]
    with closing(sqlite3.connect(db)) as connection, connection:
        for machine, public_id in zip(new, fixtures):
            connection.execute("UPDATE machine_ids SET public_id=? WHERE public_id=?", (public_id, machine["id"]))
    server = Server(db)
    try:
        server.call("DELETE", "/abc", status=409)
        for machine, public_id in zip(new, fixtures):
            assert server.call("GET", "/" + public_id[:12])["name"] == machine["name"]
    finally:
        server.close()


def test_live_branch(root, cpus=1):
    db = root / "branches.sqlite3"
    disk = root / "shared.img"
    disk.write_bytes(bytes(65536))
    disk.chmod(0o444)
    server = Server(db)
    try:
        parent = "/" + str(server.call("POST", body={"options": {
            "branchable": True, "cpus": cpus, "distro": "none", "data": str(disk)}}, status=201)["id"])
        server.call("POST", parent + "/branch", status=409)
        server.call("POST", parent + "/start")
        server.wait(parent + "/logs", lambda b: b"unkernel base shell" in b)
        def managed_cli(command, *args, stdin=None):
            result = subprocess.run([RUNNER, command, *args, "--api", server.url.removesuffix("/v1/machines")],
                                    env=dict(os.environ, UNKERNEL_API_TOKEN=server.token),
                                    input=stdin, capture_output=True, check=True, timeout=30)
            return result.stdout
        name = server.call("GET", parent)["name"]
        for command in ("ls", "ps"):
            assert managed_cli(command).splitlines()[1].split() == [parent[1:13].encode(), name.encode(), b"running"]
        assert b"SESSION_OK" in managed_cli("sh", parent[1:13], stdin=b"echo SESSION_'OK'; exit\n")
        subprocess.run(["node", Path(__file__).with_name("terminals.mjs"), server.url + parent],
                       env=dict(os.environ, UNKERNEL_API_TOKEN=server.token), check=True, timeout=60)
        if cpus > 1:
            # The base initramfs has no taskset. Keep a guest process blocked
            # on a FIFO, then wake it in the child after both CPUs resume.
            server.call("POST", parent+"/stdin", b"""mkfifo /tmp/branch-go; (read v </tmp/branch-go; echo "SMP_${v}_$(cat /sys/devices/system/cpu/online)") &\n""")
        server.call("POST", parent + "/stdin", b"v=before; printf ABC | dd of=/dev/wda bs=1 count=3 2>/dev/null && echo DISK_'READY'\n")
        server.wait(parent + "/logs", lambda b: b"\nDISK_READY" in b)
        child = server.call("POST", parent + "/branch", status=201)
        assert child["parent_id"] == parent[1:] and child["state"] == "created"
        assert child["can_branch"]
        child = "/" + str(child["id"])
        unstarted = server.call("POST", child+"/branch", status=201)
        assert unstarted["can_branch"] and unstarted["parent_id"] == child[1:]
        unstarted = "/" + str(unstarted["id"])
        server.call("POST", parent+"/stdin", b"v=after; printf XYZ | dd of=/dev/wda bs=1 count=3 2>/dev/null; echo PARENT_'CHANGED'\n")
        server.wait(parent + "/logs", lambda b: b"\nPARENT_CHANGED" in b)
        server.call("POST", child + "/start")
        cmd = b'echo "STATE_${v}_$(dd if=/dev/wda bs=1 count=3 2>/dev/null)"\n'
        if cpus > 1:
            server.call("POST", child+"/stdin", b"echo resumed >/tmp/branch-go\n")
            server.wait(child+"/logs", lambda b: b"SMP_resumed_0-1" in b)
        server.call("POST", child+"/stdin", cmd)
        server.wait(child+"/logs", lambda b: b"\nSTATE_before_ABC" in b)
        server.call("POST", child+"/stdin", b"v=child; printf DEF | dd of=/dev/wda bs=1 count=3 2>/dev/null; echo CHILD_'CHANGED'\n")
        server.wait(child+"/logs", lambda b: b"\nCHILD_CHANGED" in b)
        server.call("POST", parent+"/stdin", cmd)
        server.wait(parent+"/logs", lambda b: b"\nSTATE_after_XYZ" in b)
        cli = subprocess.run([RUNNER, "branch", child[1:13], "--api", server.url.split("/v1/")[0]],
                             env=dict(os.environ, UNKERNEL_API_TOKEN=server.token),
                             capture_output=True, check=True, timeout=45)
        grandchild = "/" + str(json.loads(cli.stdout)["id"])
        for path in (parent,child):
            server.call("POST", path+"/stop")
            server.wait(path, lambda m: m["state"]=="exited")
            server.call("DELETE", path, status=204)
        assert not any(disk.read_bytes())
    finally:
        server.close()
    server = Server(db)
    try:
        # The never-started branch remains independently branchable after deleting
        # its ancestors and reopening the registry.
        assert server.call("GET", unstarted)["can_branch"]
        leaf = "/" + str(server.call("POST", unstarted+"/branch", status=201)["id"])
        server.call("DELETE", unstarted, status=204)
        server.call("POST", leaf+"/start")
        server.call("POST", leaf+"/stdin", cmd)
        server.wait(leaf+"/logs", lambda b: b"\nSTATE_before_ABC" in b)
        server.call("POST", leaf+"/stop")
        server.wait(leaf, lambda m: m["state"]=="exited")
        server.call("DELETE", leaf, status=204)
        assert server.call("GET", grandchild)["parent_id"] == child[1:]
        server.call("POST", grandchild+"/start")
        server.call("POST", grandchild+"/stdin", cmd)
        server.wait(grandchild+"/logs", lambda b: b"\nSTATE_child_DEF" in b)
        server.call("POST", grandchild+"/stop")
        server.wait(grandchild, lambda m: m["state"]=="exited")
        server.call("DELETE", grandchild,status=204)
        assert not list(Path(str(db)+".workers").glob("branch-*/state.kw"))
    finally:
        server.close()


def test_delete_ssh_branch(root):
    db = root.resolve() / "delete-branch.sqlite"
    server = Server(db)
    locks = Path(str(db) + ".workers")
    owners = [secrets.token_hex(32) for _ in range(3)]
    disks = [locks / f"ssh-{owner}.img" for owner in owners]
    try:
        machines = []
        for disk in disks:
            disk.write_bytes(disk.name.encode())
            machines.append(server.call("POST", body={"command": "boot", "args": ["--data=" + str(disk)]}, status=201)["id"])
    finally:
        server.close()

    with closing(sqlite3.connect(db)) as conn, conn:
        ids = [conn.execute("SELECT row_id FROM machine_ids WHERE public_id=?", (mid,)).fetchone()[0] for mid in machines]
        for index, mid in enumerate(ids):
            conn.execute("INSERT INTO ssh_accounts(fingerprint,machine_id,guest,disk_bytes,daily_seconds) VALUES(?,?,'alpine',128,60)", (owners[index], mid))
            if index:
                folder = locks / f"branch-{index}"
                folder.mkdir()
                checkpoint = folder / "state.kw"
                if index == 1:
                    checkpoint.write_bytes(b"pending restore")
                    os.link(disks[index], checkpoint.with_suffix(".disk"))
                conn.execute("INSERT INTO branches VALUES(?,?,?)", (mid, ids[0], str(checkpoint)))

    server = Server(db)
    try:
        for index in (1, 2):
            server.call("DELETE", "/" + machines[index], status=204)
            assert not disks[index].exists() and not (locks / f"branch-{index}").exists()
            assert disks[0].read_bytes() == disks[0].name.encode()
            if index == 1:
                assert disks[2].read_bytes() == disks[2].name.encode()
    finally:
        server.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as temp:
        test(Path(temp))
        test_live_branch(Path(temp))
        test_inventory(Path(temp))
        test_delete_ssh_branch(Path(temp))
        smp_root = Path(temp) / "smp"
        smp_root.mkdir()
        test_live_branch(smp_root, cpus=2)
    print("Passed auth, lifecycle, SQLite persistence, checkpoint restore and crash cleanup")
