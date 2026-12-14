#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise SDK keys, lifecycle, execution, binary files, and a real Alpine PTY."""
import hashlib
import json
import os
import secrets
import sqlite3
import subprocess
import tempfile
from contextlib import closing, ExitStack
from pathlib import Path
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import Request, urlopen

from ssh import GATEWAY, ROOT, port, process, ready
from unkernel_sdk import Client, SandboxError
from websockets.exceptions import ConnectionClosed, InvalidStatus

ORIGIN = "https://workspace.test"


def call(url, method="GET", body=None, **headers):
    data = json.dumps(body).encode() if body is not None else None
    request = Request(url, method=method, data=data, headers={
        **headers, "Origin": ORIGIN, "Content-Type": "application/json",
    })
    with urlopen(request, timeout=10) as response:
        value = response.read()
        return (json.loads(value) if value else None), response.headers


def key_for(temp, name, ssh_port, admin):
    key = temp / name
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
    link = subprocess.check_output(
        ["ssh", "-F", "/dev/null", "-T", "-i", key, "-o", "BatchMode=yes",
         "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=accept-new",
         "-o", f"UserKnownHostsFile={temp}/known_hosts", "-p", str(ssh_port), "ui@127.0.0.1"],
        text=True, timeout=10,
    ).strip()
    url = urlsplit(next(line for line in link.splitlines() if line.startswith(ORIGIN)))
    endpoint = admin + "/v1/workspaces" + url.path
    _, headers = call(endpoint + "/session", "POST", Authorization="Bearer " + url.fragment.split("=")[1])
    cookie = headers["Set-Cookie"].split(";")[0]
    info, headers = call(endpoint + "/api-keys", "POST", {"name": name}, Cookie=cookie)
    assert headers["Cache-Control"] == "no-store"
    listed, _ = call(endpoint + "/api-keys", Cookie=cookie)
    assert listed == [{field: info[field] for field in ("id", "name", "created_at")}]
    return endpoint, cookie, info


def reject(status, action):
    try:
        action()
    except (SandboxError, HTTPError, InvalidStatus) as error:
        actual = (error.status if isinstance(error, SandboxError) else error.code
                  if isinstance(error, HTTPError) else error.response.status_code)
        assert actual == status, error
    else:
        raise AssertionError(f"expected HTTP {status}")


def main():
    with tempfile.TemporaryDirectory() as directory, ExitStack() as services:
        temp = Path(directory)
        api_port, ssh_port, admin_port = port(), port(), port()
        api, admin = f"http://127.0.0.1:{api_port}", f"http://127.0.0.1:{admin_port}"
        config = temp / "gateway.toml"
        config.write_text(f'listen = "127.0.0.1:{ssh_port}"\nadmin-listen = "127.0.0.1:{admin_port}"\n'
                          f'api = "{api}"\nhost-key = "{temp}/host"\ngateway-database = "{temp}/gateway.sqlite"\n'
                          'guest = "alpine"\ncpus = 1\nnetwork = false\nmemory-mib = 512\n')
        env = {**os.environ, "UNKERNEL_API_TOKEN": secrets.token_hex(32),
               "UNKERNEL_WORKSPACE_ORIGIN": ORIGIN, "UNKERNEL_ADMIN_TOKEN": "test-admin", "UNKERNEL_WORKERD_DIR": directory,
               "UNKERNEL_WORKERD_OS": "linux", "UNKERNEL_WORKERD_CPUS": "1"}
        command = [ROOT / "native/examples/workerd/serve.sh", f"--socket-addr=api=127.0.0.1:{api_port}"]
        worker = services.enter_context(process(command, env=env))
        ready(api_port, worker)
        gateway = services.enter_context(process([GATEWAY, "ssh-server", "--config", config], env=env))
        ready(ssh_port, gateway)
        dashboard, cookie, key = key_for(temp, "owner", ssh_port, admin)
        other_dashboard, other_cookie, stranger_key = key_for(temp, "stranger", ssh_port, admin)
        reject(404, lambda: call(other_dashboard + "/api-keys/" + key["id"], "DELETE", Cookie=other_cookie))
        with closing(sqlite3.connect(temp / "gateway.sqlite")) as db, db:
            digest, = db.execute("SELECT digest FROM ssh_sdk_keys WHERE id=?", (key["id"],)).fetchone()
        assert digest == hashlib.sha256(key["token"].encode()).digest()
        owner = Client(key["token"], base_url=admin)
        stranger = Client(stranger_key["token"], base_url=admin)
        sandbox = owner.create("sdk-test")
        assert owner.create("sdk-test").key == owner.get("sdk-test").key == sandbox.key
        reject(409, lambda: owner.create("sdk-test", os="debian"))
        assert sandbox.info()["sdk_name"] == "sdk-test"
        assert call(dashboard + "/guests", Cookie=cookie)[0][0]["key"] == sandbox.key
        assert stranger.list() == []
        reject(404, stranger.sandbox(sandbox.key).info)
        reject(404, lambda: stranger.get("sdk-test"))
        reject(404, stranger.sandbox(sandbox.key).pty)

        result = sandbox.exec("/bin/sh", ["-c", "echo output; echo error >&2; exit 7"], timeout_ms=120_000)
        assert result == {"stdout": "output\n", "stderr": "error\n", "exit_code": 7, "signal": None}, result
        data = b"zero \0 and non-UTF-8 \xff"
        sandbox.write_file("./sdk #.bin", data)
        assert sandbox.read_file("./sdk #.bin") == data
        reject(404, lambda: sandbox.read_file("/tmp/sdk-missing"))
        with sandbox.pty() as terminal:
            assert json.loads(terminal.recv(timeout=125)) == {"type": "ready"}
            terminal.send(json.dumps({"cols": 100, "rows": 30}))
            terminal.send(b"stty size; printf 'sdk-''pty-marker\\n'; exit\r")
            output = b"".join(frame for frame in terminal if isinstance(frame, bytes))
            assert b"30 100" in output and b"sdk-pty-marker" in output, output[-2000:]
        sandbox.stop()
        reject(409, lambda: sandbox.exec("true"))
        sandbox.start()
        sandbox.restart()
        assert sandbox.read_file("./sdk #.bin") == data
        sandbox.delete()
        reject(404, sandbox.info)
        reject(404, lambda: owner.get("sdk-test"))

        if os.getenv("UNKERNEL_TEST_ALL_SDKS") == "1":
            examples = [
                (["node", "examples/quickstart.mjs"], "typescript"),
                ([os.environ.get("PYTHON", "python3"), "examples/quickstart.py"], "python"),
                (["mix", "run", "examples/quickstart.exs"], "elixir"),
                (["gleam", "run", "-m", "quickstart", "--", admin], "gleam"),
            ]
            for command, sdk in examples:
                directory = ROOT / "native/sdk" / sdk
                output = subprocess.check_output(command, cwd=directory, timeout=180, env={
                    **os.environ, "UNKERNEL_API_KEY": key["token"], "UNKERNEL_BASE_URL": admin,
                    "PYTHONPATH": str(ROOT / "native/sdk/python"),
                })
                assert b"30 100" in output, (sdk, output[-2000:])
                print(f"PASS: {sdk} SDK example")
            owner.get("sdk-demo").delete()

        sandbox = owner.create("sdk-test")
        reject(404, lambda: sandbox.read_file("./sdk #.bin"))
        with sandbox.pty() as terminal:
            assert json.loads(terminal.recv(timeout=125)) == {"type": "ready"}
            call(dashboard + "/api-keys/" + key["id"], "DELETE", Cookie=cookie)
            reject(401, owner.list)
            # Revocation also closes an already-attached terminal.
            try:
                while True:
                    terminal.recv(timeout=10)
            except ConnectionClosed:
                pass
        assert call(dashboard + "/api-keys", Cookie=cookie)[0] == []
        db = (temp / "gateway.sqlite").read_bytes()
        assert key["token"].encode() not in db
        print("PASS: SDK ownership, lifecycle, commands, files, PTY resize and key revocation")


if __name__ == "__main__":
    main()
