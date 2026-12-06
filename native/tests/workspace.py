# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise token redemption and guest ownership with two real SSH keys."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile
from urllib.error import HTTPError
from urllib.request import Request, urlopen

ORIGIN = "https://workspace.test"


def request(url, method="GET", **headers):
    try:
        response = urlopen(Request(url, method=method, headers=headers), timeout=5)
    except HTTPError as error:
        response = error
    with response:
        return response.status, response.headers, response.read()


def check(directory):
    root = Path(directory)
    binary = Path("target/release/unkernel-gateway").resolve()
    (root / "gateway.toml").write_text(
        'listen="127.0.0.1:0"\nadmin-listen="127.0.0.1:0"\n'
        'gateway-database="gateway.sqlite"\nhost-key="host"\n'
    )
    env = dict(os.environ, UNKERNEL_API_TOKEN="test-worker",
               UNKERNEL_ADMIN_TOKEN="test-admin", UNKERNEL_WORKSPACE_ORIGIN=ORIGIN)
    with subprocess.Popen([binary, "ssh-server", "--config", "gateway.toml"], cwd=root,
                          env=env, stderr=subprocess.PIPE, text=True) as gateway:
        try:
            http = gateway.stderr.readline().split("http://")[1].split("/")[0]
            port = gateway.stderr.readline().strip().rsplit(":", 1)[1]
            sessions = []
            for name in ("alice", "bob"):
                key = root / name
                subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", key], check=True)
                output = subprocess.check_output(
                    ["ssh", "-F", "/dev/null", "-T", "-i", key, "-o", "BatchMode=yes",
                     "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=accept-new",
                     "-o", f"UserKnownHostsFile={root}/known_hosts", "-p", port, "ui@127.0.0.1"],
                    text=True, timeout=10)
                match = re.search(re.escape(ORIGIN) + r"/([a-f0-9]{32})#key=([a-f0-9]{64})", output)
                assert match, "SSH did not issue a workspace link"
                workspace, ticket = match.groups()
                api = f"http://{http}/v1/workspaces/{workspace}"
                headers = {"Origin": ORIGIN, "Authorization": "Bearer " + ticket}
                assert request(api + "/guests")[0] == 401
                status, response, _ = request(api + "/session", "POST", **headers)
                assert status == 204
                cookie = response["Set-Cookie"].split(";")[0]
                assert request(api + "/session", "POST", **headers)[0] == 401
                assert json.loads(request(api + "/guests", Cookie=cookie)[2]) == []
                fingerprint = hashlib.sha256(base64.b64decode(key.with_suffix(".pub").read_text().split()[1])).hexdigest()
                sessions.append((api, cookie, fingerprint))
            alice, cookie_a, owner = sessions[0]
            bob, cookie_b, _ = sessions[1]
            with sqlite3.connect(root / "gateway.sqlite") as db:
                db.execute("INSERT INTO ssh_placements VALUES(?, 'primary')", (owner,))
            assert request(bob + f"/guests/{owner}/monitor", Cookie=cookie_b)[0] == 404
            assert request(alice + f"/guests/{owner}/monitor", Cookie=cookie_b)[0] == 401
            assert request(alice + "/guests", Cookie=cookie_b)[0] == 401
            assert request(bob + "/events", Cookie=cookie_a)[0] == 401
            assert request(bob + f"/guests/{owner}/stop", "POST", Origin=ORIGIN, Cookie=cookie_b)[0] == 404
            assert request(alice + f"/guests/{owner}/stop", "POST", Origin="https://other.test", Cookie=cookie_a)[0] == 403
        finally:
            gateway.terminate()
            gateway.wait(timeout=5)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(directory)
    print("Workspace token and ownership checks passed")
