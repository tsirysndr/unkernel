# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Exercise token redemption and guest ownership with two real SSH keys."""
from contextlib import closing
import base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread
import hashlib
import json
import os
from pathlib import Path
import re
import select
import struct
import sqlite3
import subprocess
import tempfile
from urllib.error import HTTPError
from urllib.request import Request, urlopen

ORIGIN = "https://workspace.test"


def request(url, method="GET", data=None, **headers):
    try:
        response = urlopen(Request(url, data=data, method=method, headers=headers), timeout=5)
    except HTTPError as error:
        response = error
    with response:
        return response.status, response.headers, response.read()


class DisposableMachine(BaseHTTPRequestHandler):
    instance = "a" * 64
    state = "running"
    operations = []

    def log_message(self, *args):
        pass

    def reply(self, status, value=None):
        self.send_response(status)
        self.end_headers()
        if value is not None:
            self.wfile.write(json.dumps(value).encode())

    def do_GET(self):
        if self.path.startswith("/v1/machines/"):
            self.reply(404)  # This fixture does not implement a terminal.
            return
        assert self.path.startswith("/v1/ssh-machines/")
        self.reply(200, {"id": self.instance, "state": self.state, "disk_node":"c"*32,"remaining_seconds":3600})

    def do_PUT(self):
        assert self.path.startswith("/v1/ssh-machines/")
        self.operations.append("claim")
        type(self).state = "running"
        self.reply(200, {"id": self.instance})

    def do_POST(self):
        if self.path == "/v1/workspace-disks":
            params=json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            if params["action"]=="attach":
                type(self).remote=params["remote"]
                self.reply(204)
                return
            assert params["action"]=="list"
            self.reply(200,[])
            return
        assert self.path == f"/v1/machines/{self.instance}/stop"
        self.operations.append("stop")
        type(self).state = "exited"
        self.reply(200, {"state": self.state})

    def do_DELETE(self):
        assert self.path == f"/v1/machines/{self.instance}" and self.state == "exited"
        self.operations.append("delete")
        type(self).state = None
        self.reply(204)


def rex_control(client, requests):
    with subprocess.Popen([*client, "rex __internal dial-stdio"], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as tunnel:
        try:
            key = base64.b64encode(os.urandom(16)).decode()
            tunnel.stdin.write(
                f"GET /api/control HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\n"
                f"Upgrade: websocket\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n"
                "Sec-WebSocket-Protocol: rex.control.v1\r\n\r\n".encode()
            )
            tunnel.stdin.flush()
            assert select.select([tunnel.stdout], [], [], 10)[0], "Rex handshake timed out"
            assert b" 101 " in tunnel.stdout.readline()
            while tunnel.stdout.readline().strip():
                pass

            def send(value):
                body = json.dumps(value).encode()
                length = bytes([128 + len(body)]) if len(body) < 126 else b"\xfe" + struct.pack(">H", len(body))
                mask = os.urandom(4)
                tunnel.stdin.write(b"\x81" + length + mask
                                   + bytes(v ^ mask[i % 4] for i, v in enumerate(body)))
                tunnel.stdin.flush()

            def read():
                head = tunnel.stdout.read(2)
                assert len(head) == 2, tunnel.stderr.read()
                length = head[1] & 127
                if length in (126, 127):
                    length = int.from_bytes(tunnel.stdout.read(2 if length == 126 else 8), "big")
                return json.loads(tunnel.stdout.read(length))

            send({"type": "hello", "protocol_version": 1, "api_revision": 31,
                  "client": {"kind": "app", "name": "workspace-test"}})
            assert read()["type"] == "welcome"
            replies = []
            for index, (method, payload) in enumerate(requests):
                send({"type": "request", "id": str(index), "method": method, "payload": payload})
                while True:
                    response = read()
                    if response.get("type") == "response" and response.get("id") == str(index):
                        assert "error" not in response, response
                        replies.append(response["payload"])
                        break
            return replies
        finally:
            tunnel.terminate()
            tunnel.wait(timeout=10)


def check_private_disk(root, gateway, alice, cookie, owner, worker_port):
    import socket
    import time
    with closing(socket.socket()) as sock:
        sock.bind(("127.0.0.1",0))
        port=sock.getsockname()[1]
    token=os.urandom(32).hex()
    env=dict(os.environ,UNKERNEL_API_TOKEN=token,UNKERNEL_WORKERD_VOLUME_PROVIDER=os.path.abspath(os.environ["UKDISK_TEST_PROVIDER"]))
    with subprocess.Popen(["bun","native/examples/private-worker/storage.js",root/"provider","--listen",f"127.0.0.1:{port}"],env=env) as proc:
        try:
            for _ in range(100):
                try:
                    status,_,body=request(f"http://127.0.0.1:{port}/v1/ssh-node",Authorization="Bearer "+token)
                    if status==200: break
                except OSError: pass
                time.sleep(.05)
            node=json.loads(body)["id"]
            with closing(sqlite3.connect(root/"gateway.sqlite")) as db,db:
                db.execute("INSERT INTO ssh_private_workers(slot,owner,name,expires,public_key,identity,token,port) VALUES(?,?,?,?,?,?,?,?)",
                           ("private-storage",owner,"Home storage",0,"test-key",node,token,port))
                db.execute("INSERT OR REPLACE INTO ssh_workers(slot,identity,api) VALUES(?,?,?)",("primary","c"*32,f"http://127.0.0.1:{worker_port}"))
            def dashboard(payload):
                return request(alice+"/disks","POST",json.dumps(payload).encode(),Origin=ORIGIN,Cookie=cookie,**{"Content-Type":"application/json"})[0]
            assert dashboard({"action":"create","node":node,"name":"demo","disk":"d"*64,"gib":1})==204
            rows=json.loads(request(alice+"/disks",Cookie=cookie)[2])
            disk=next(row["disks"][0]["id"] for row in rows if row["node"]==node)
            assert dashboard({"action":"attach","key":owner,"instance":DisposableMachine.instance,"node":node,"disk":disk})==204
            link=DisposableMachine.remote
            def block(op,**args):
                return request("http://"+gateway+"/v1/workspaces/volume-access","POST",json.dumps(dict(op=op,**args)).encode(),
                               Authorization="Bearer "+link["token"],**{"Content-Type":"application/json"})
            assert block("attach")[0]==200
            status,_,body=block("open")
            assert status==200,body
            lease=json.loads(body)["lease"]
            data=base64.b64encode(os.urandom(131072)).decode()
            assert block("write",lease=lease,offset=4096,length=131072,data=data)[0]==200
            assert block("flush",lease=lease,offset=0,length=0)[0]==200
            assert json.loads(block("read",lease=lease,offset=4096,length=131072)[2])==data
            assert block("release",lease=lease)[0]==200
            assert block("detach")[0]==200
            assert block("open")[0]==401
            assert dashboard({"action":"delete","node":node,"disk":disk})==204
        finally:
            proc.terminate()
            proc.wait(timeout=5)
            with closing(sqlite3.connect(root/"gateway.sqlite")) as db,db:
                db.execute("DELETE FROM ssh_workers WHERE slot='primary'")
                db.execute("DELETE FROM ssh_private_workers WHERE slot='private-storage'")


def check(directory):
    root = Path(directory)
    binary = Path("target/release/unkernel-gateway").resolve()
    worker = ThreadingHTTPServer(("127.0.0.1", 0), DisposableMachine)
    Thread(target=worker.serve_forever, daemon=True).start()
    (root / "gateway.toml").write_text(
        f'api="http://127.0.0.1:{worker.server_port}"\n'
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
                # Bind this ticket to a WebCrypto key just as the browser does.
                browser_key = root / (name + ".jwk")
                public = subprocess.check_output(["node", "--input-type=module", "-e", """
                    import {writeFileSync} from 'node:fs';
                    const k = await crypto.subtle.generateKey({name:'ECDSA',namedCurve:'P-256'},true,['sign','verify']);
                    writeFileSync(process.argv[1], JSON.stringify(await crypto.subtle.exportKey('jwk',k.privateKey)));
                    console.log(Buffer.from(await crypto.subtle.exportKey('raw',k.publicKey)).toString('base64url'));
                """, browser_key], text=True).strip()
                headers["X-Workspace-Public-Key"] = public
                status, response, _ = request(api + "/session", "POST", **headers)
                assert status == 204
                cookie = response["Set-Cookie"].split(";")[0]
                assert request(api + "/session", "POST", **headers)[0] == 401
                assert json.loads(request(api + "/guests", Cookie=cookie)[2]) == []
                fingerprint = hashlib.sha256(base64.b64decode(key.with_suffix(".pub").read_text().split()[1])).hexdigest()
                info = json.loads(request(api + "/session", Cookie=cookie)[2])
                expected = subprocess.check_output(["ssh-keygen", "-lf", key.with_suffix(".pub")], text=True).split()[1]
                assert info["fingerprint"] == expected
                sessions.append((api, cookie, fingerprint))
            alice, cookie_a, owner = sessions[0]
            bob, cookie_b, _ = sessions[1]
            workspace = alice.rsplit("/", 1)[1]
            with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
                db.execute("UPDATE ssh_workspaces SET expires=unixepoch()-1 WHERE id=?", (workspace,))
            assert request(alice + "/session", Cookie=cookie_a)[0] == 401
            nonce = json.loads(request(alice + "/session/challenge", "POST", Origin=ORIGIN)[2])
            def proof(name):
                signed = subprocess.check_output(["node", "--input-type=module", "-e", """
                    import {readFileSync} from 'node:fs';
                    const k=await crypto.subtle.importKey('jwk',JSON.parse(readFileSync(process.argv[1])),
                              {name:'ECDSA',namedCurve:'P-256'},false,['sign']);
                    const sig=await crypto.subtle.sign({name:'ECDSA',hash:'SHA-256'},k,new TextEncoder().encode(process.argv[2]));
                    console.log(Buffer.from(sig).toString('base64url'));
                """, root / (name + ".jwk"), f"unkernel-workspace-refresh:v1:{workspace}:{nonce}"], text=True).strip()
                return json.dumps({"nonce": nonce, "signature": signed}).encode()
            def renew(body):
                return request(alice + "/session/renew", "POST", data=body,
                               Origin=ORIGIN, **{"Content-Type": "application/json", "Cookie": cookie_a})
            assert renew(proof("bob"))[0] == 401
            body = proof("alice")
            code, response, _ = renew(body)
            assert code == 204 and renew(body)[0] == 401
            cookie_a = response["Set-Cookie"].split(";")[0]
            assert request(alice + "/session", Cookie=cookie_a)[0] == 200
            with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
                db.execute("INSERT INTO ssh_placements VALUES(?, 'primary')", (owner,))
            assert request(bob + f"/guests/{owner}/monitor", Cookie=cookie_b)[0] == 404
            assert request(alice + f"/guests/{owner}/monitor", Cookie=cookie_b)[0] == 401
            assert request(alice + "/guests", Cookie=cookie_b)[0] == 401
            assert request(bob + "/events", Cookie=cookie_a)[0] == 401
            assert request(bob + f"/guests/{owner}/stop", "POST", Origin=ORIGIN, Cookie=cookie_b)[0] == 404
            assert request(alice + f"/guests/{owner}/stop", "POST", Origin="https://other.test", Cookie=cookie_a)[0] == 403
            disk_body = json.dumps({"action":"attach","key":owner,"instance":DisposableMachine.instance,
                                    "disk":"d"*64,"node":"e"*32}).encode()
            with closing(sqlite3.connect(root / "gateway.sqlite")) as db, db:
                db.execute("INSERT INTO ssh_private_workers(slot,owner,name,expires,public_key,identity,token,port) VALUES(?,?,?,?,?,?,?,?)",
                           ("private-alice",owner,"Alice disk",0,"enrolled","alice-storage","worker-token",worker.server_port))
            alice_servers=json.loads(request(alice + "/disks", Cookie=cookie_a)[2])
            bob_servers=json.loads(request(bob + "/disks", Cookie=cookie_b)[2])
            assert any(server["name"]=="Alice disk" for server in alice_servers), alice_servers
            assert all(server["name"]!="Alice disk" for server in bob_servers), bob_servers
            assert request(bob + "/disks","POST",json.dumps({"action":"create","node":"alice-storage","disk":"1"*64,"name":"scratch","gib":1}).encode(),
                           Cookie=cookie_b,Origin=ORIGIN,**{"Content-Type":"application/json"})[0]==404
            assert request(alice + "/disks", Cookie=cookie_b)[0] == 401
            assert request(bob + "/disks", "POST", disk_body, Origin=ORIGIN, Cookie=cookie_b,
                           **{"Content-Type":"application/json"})[0] == 404
            assert request(alice + "/disks", "POST", disk_body, Origin="https://other.test", Cookie=cookie_a,
                           **{"Content-Type":"application/json"})[0] == 403
            if os.environ.get("UKDISK_TEST_PROVIDER"):
                check_private_disk(root,http,alice,cookie_a,owner,worker.server_port)
            client = ["ssh", "-F", "/dev/null", "-T", "-i", root / "alice", "-o", "BatchMode=yes",
                      "-o", "IdentitiesOnly=yes", "-o", f"UserKnownHostsFile={root}/known_hosts",
                      "-p", port, "alpine@127.0.0.1"]
            action = alice + f"/guests/{owner}"
            assert request(action + "/stop", "POST", Origin=ORIGIN, Cookie=cookie_a)[0] == 204
            for _ in range(2):
                status = subprocess.check_output([*client, "rex __internal autostart-status"], timeout=10)
                assert json.loads(status)["config"]["hash"] == "unkernel-boot"
            saved_session = "session:11111111-1111-4111-8111-111111111111"
            saved_block = "block:22222222-2222-4222-8222-222222222222"
            saved_window = "window:33333333-3333-4333-8333-333333333333"
            boot, focused_block, terminal = rex_control(client, [
                ("session.bootstrap", {"event_scope": "session", "attach_session_ids": [saved_session]}),
                ("session.focus_block", {"session_id": saved_session, "block_id": saved_block}),
                ("data.connect", {"session_id": saved_session, "block_id": saved_block,
                                  "data_ref_id": "terminal", "subprotocol": "rex.data.terminal.v1"}),
            ])
            assert boot.get("selected_session") and terminal.get("ticket")
            revision = boot["selected_session"]["view"]["revision"]
            assert focused_block == {"revision": revision}
            assert DisposableMachine.state == "exited" and DisposableMachine.operations == ["stop"]
            _, focused_window = rex_control(client, [
                ("session.bootstrap", {"event_scope": "session", "attach_session_ids": [saved_session]}),
                ("session.focus_window", {"session_id": saved_session, "window_id": saved_window}),
            ])
            assert focused_window == {"revision": revision}
            assert DisposableMachine.state == "running" and DisposableMachine.operations == ["stop", "claim"]
            assert request(action + "/stop", "POST", Origin=ORIGIN, Cookie=cookie_a)[0] == 204
            rex_control(client, [("session.bootstrap", {"event_scope": "session"}),
                                 ("client.key", {"key": {"key": "enter"}})])
            assert DisposableMachine.state == "running" and DisposableMachine.operations == ["stop", "claim"] * 2
            assert request(action + "/stop", "POST", Origin=ORIGIN, Cookie=cookie_a)[0] == 204
            assert request(action + "/start", "POST", Origin=ORIGIN, Cookie=cookie_a)[0] == 204
            assert DisposableMachine.state == "running" and DisposableMachine.operations == ["stop", "claim"] * 3
            DisposableMachine.operations.clear()
            target = f"/guests/{owner}/instances/{DisposableMachine.instance}"
            assert request(bob + target, "DELETE", Origin=ORIGIN, Cookie=cookie_b)[0] == 404
            assert request(alice + target, "DELETE", Origin="https://other.test", Cookie=cookie_a)[0] == 403
            assert request(alice + target[:-1] + "b", "DELETE", Origin=ORIGIN, Cookie=cookie_a)[0] == 409
            assert DisposableMachine.operations == []
            assert request(alice + target, "DELETE", Origin=ORIGIN, Cookie=cookie_a)[0] == 204
            assert DisposableMachine.operations == ["stop", "delete"]
            assert json.loads(request(alice + "/guests", Cookie=cookie_a)[2]) == []
            for op in ("autostart-status", "dial-stdio", "autostart-status"):
                result = subprocess.run([*client, "rex __internal " + op], capture_output=True, timeout=10)
                assert result.returncode and b"sandbox deleted" in result.stderr, result.stderr
            assert DisposableMachine.operations == ["stop", "delete"]
            # The mock has no terminal transport, but the explicit shell may claim the retained disk.
            subprocess.run(client, input=b"", capture_output=True, timeout=10)
            assert DisposableMachine.operations == ["stop", "delete", "claim"]
        finally:
            worker.shutdown()
            worker.server_close()
            gateway.terminate()
            gateway.wait(timeout=5)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        check(directory)
    print("Workspace token and ownership checks passed")
