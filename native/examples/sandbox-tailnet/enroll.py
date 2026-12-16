#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Forced SSH command. The authorized key fixes the worker slot."""
from contextlib import closing, contextmanager
import base64
import fcntl
import hashlib
import hmac
import json
import os
import re
import secrets
import sqlite3
import subprocess
import sys
from pathlib import Path
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

CONFIG = Path("/etc/unkernel-headscale")
STATE = Path("/var/lib/unkernel-sandbox-enrollment")
GATEWAY = "file:/var/lib/unkernel-gateway/gateway.sqlite3?mode=ro"
POLICY = {"grants": [{"src": ["autogroup:member"], "dst": ["autogroup:self"], "ip": ["*"]}]}


@contextmanager
def database(path, *, uri=False):
    # The inner context commits or rolls back. The outer one releases the
    # database and WAL descriptors even if the request raises an exception.
    with closing(sqlite3.connect(path, uri=uri)) as db, db:
        yield db


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def control(*args):
    result = subprocess.run(["/usr/local/bin/unkernel-headscale", "-c", str(CONFIG / "config.yaml"),
                             *args, "-o", "json"], capture_output=True, timeout=10, check=True)
    return json.loads(result.stdout)


def worker_client(api, token, limit=None):
    http = build_opener(ProxyHandler({}), NoRedirect())

    def get(path):
        # Cloudflare refuses Python's default User-Agent on workers.dev.
        headers = {"Authorization": "Bearer " + (token or os.environ["UNKERNEL_API_TOKEN"]),
                   "User-Agent": "unkernel-enroll/1"}
        with http.open(Request(api.rstrip("/") + path, headers=headers), timeout=5) as r:
            if limit is None:
                return json.load(r)
            data = r.read(limit + 1)
            if len(data) > limit:
                raise ValueError("worker response too large")
            return json.loads(data)

    return get


def authorize(slot, account, instance):
    with database(GATEWAY, uri=True) as db:
        route = db.execute("""
            SELECT coalesce(g.fingerprint,p.fingerprint),w.api,w.token,w.identity
            FROM ssh_placements p JOIN ssh_workers w USING(slot)
            LEFT JOIN ssh_guest_owners g ON g.owner=p.fingerprint
            WHERE p.fingerprint=? AND p.slot=? AND NOT EXISTS
            (SELECT 1 FROM ssh_moves WHERE owner=p.fingerprint AND source=p.slot)
        """, (account, slot)).fetchone()
    if route is None:
        raise ValueError("invalid placement")
    owner, api, token, identity = route
    get = worker_client(api, token)
    if get("/v1/ssh-node")["id"] != identity:
        raise ValueError("worker identity changed")
    guest = get("/v1/ssh-machines/" + account)
    if guest["id"] != instance or guest["state"] != "running":
        raise ValueError("instance changed")
    return owner, guest["name"].replace("_", "-").lower()


def tab_route(token):
    """The ssh_tabs row whose bearer token matches: a browser tab worker
    (native/examples/try/PROTOCOL.md) reachable on the gateway's loopback."""
    with database(GATEWAY, uri=True) as db:
        rows = db.execute("""SELECT owner, instance, port, token, name FROM ssh_tabs
            WHERE port IS NOT NULL AND state IN ('live', 'closed')""").fetchall()
    route = None
    for owner, instance, port, stored, name in rows:
        # Compare every row so that timing does not reveal a match.
        if hmac.compare_digest(stored.encode(), token.encode()):
            route = (owner, instance, port, stored, name)
    return route


def authorize_tab(route, account, instance):
    owner, expected, port, token, name = route
    if account != owner or instance != expected:
        raise ValueError("invalid tab placement")
    get = worker_client("http://127.0.0.1:%d" % port, token)
    guest = get("/v1/ssh-machines/" + account)
    if guest["id"] != instance or guest["state"] != "running":
        raise ValueError("instance changed")
    return owner, name


def browser_network(secret):
    if not re.fullmatch(r"[a-f0-9]{64}", secret):
        raise ValueError("invalid browser network credential")
    return hashlib.sha256(b"unkernel.try.network.v1\0" + bytes.fromhex(secret)).hexdigest()


def authorize_release(slot, account):
    """A worker releasing a node of an account it hosts; the guest may be gone."""
    with database(GATEWAY, uri=True) as db:
        route = db.execute("""
            SELECT coalesce(g.fingerprint,p.fingerprint) FROM ssh_placements p JOIN ssh_workers w USING(slot)
            LEFT JOIN ssh_guest_owners g ON g.owner=p.fingerprint WHERE p.fingerprint=? AND p.slot=?
        """, (account, slot)).fetchone()
    if route is None:
        raise ValueError("invalid placement")
    return route[0]


def authorize_tab_release(route, account, instance):
    """A tab releasing its own node; its tunnel is already closed."""
    owner, expected, _port, _token, _name = route
    if account != owner or instance != expected:
        raise ValueError("invalid tab placement")
    return owner


def controller_user(owner):
    return "u-" + base64.b32encode(bytes.fromhex(owner)).decode().rstrip("=").lower()


def network_bindings(db):
    db.execute("""CREATE TABLE IF NOT EXISTS tab_networks (
        instance TEXT PRIMARY KEY, placement TEXT NOT NULL, network TEXT NOT NULL)""")


def unenroll(owner, instance, hostname=None):
    """Removes the instance's controller identity and the nodes of the owner's
    controller user that carry its hostname (or the given one)."""
    if hostname is not None and not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", hostname):
        raise ValueError("invalid sandbox hostname")
    username = controller_user(owner)
    STATE.mkdir(mode=0o700, exist_ok=True)
    with (STATE / "lock").open("a") as lock, database(STATE / "identities.sqlite3") as db:
        fcntl.flock(lock, fcntl.LOCK_EX)
        network_bindings(db)
        binding = db.execute("SELECT placement,network FROM tab_networks WHERE instance=?", (instance,)).fetchone()
        if binding:
            if binding[0] != owner:
                raise ValueError("invalid tab placement")
            owner = binding[1]
            username = controller_user(owner)
        hostnames = {hostname} if hostname else set()
        has_nodes = db.execute("SELECT 1 FROM sqlite_master WHERE name='nodes'").fetchone()
        if has_nodes:
            row = db.execute("SELECT owner,hostname FROM nodes WHERE instance=?", (instance,)).fetchone()
            if row is not None:
                if row[0] != owner:
                    raise ValueError("instance ownership changed")
                hostnames = {row[1]}

        removed = 0
        for node in control("nodes", "list") or []:
            if node["user"]["name"] == username and node["given_name"] in hostnames:
                control("nodes", "delete", "--identifier", str(node["id"]), "--force")
                removed += 1
        if has_nodes:
            db.execute("DELETE FROM nodes WHERE instance=?", (instance,))
        db.execute("DELETE FROM tab_networks WHERE instance=?", (instance,))
        return removed


class InvitationPending(Exception):
    pass


def device_invitation(owner, instance, network):
    """Issue a separate device identity for an already enrolled browser network."""
    with (STATE / "lock").open("a") as lock, database(STATE / "identities.sqlite3") as db:
        fcntl.flock(lock, fcntl.LOCK_EX)
        network_bindings(db)
        binding = db.execute("SELECT placement,network FROM tab_networks WHERE instance=?", (instance,)).fetchone()
        if not network or binding != (owner, network):
            raise ValueError("browser network mismatch")
        db.execute("CREATE TABLE IF NOT EXISTS device_invites(network TEXT PRIMARY KEY, issued INTEGER)")
        db.execute("DELETE FROM device_invites WHERE issued <= unixepoch()-30")
        if db.execute("SELECT 1 FROM device_invites WHERE network=?", (network,)).fetchone():
            raise InvitationPending()
        if control("policy", "get") != POLICY:
            raise ValueError("controller owner policy mismatch")
        username = controller_user(network)
        user = next(u for u in control("users", "list") if u["name"] == username)
        key = control("preauthkeys", "create", "--user", str(user["id"]), "--expiration", "5m", "--ephemeral")
        db.execute("INSERT INTO device_invites VALUES(?, unixepoch())", (network,))
        return {"authKey": key["key"]}


def enroll(owner, instance, name, network=None):
    if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", name) or len(name) > 48:
        raise ValueError("invalid sandbox hostname")
    # Full fingerprints become DNS-compatible controller usernames.
    username = controller_user(network or owner)
    STATE.mkdir(mode=0o700, exist_ok=True)
    with (STATE / "lock").open("a") as lock, database(STATE / "identities.sqlite3") as db:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if control("policy", "get") != POLICY:
            raise ValueError("controller owner policy mismatch")
        network_bindings(db)
        binding = db.execute("SELECT placement,network FROM tab_networks WHERE instance=?", (instance,)).fetchone()
        if binding and binding != (owner, network):
            raise ValueError("invalid browser network credential")
        if network and not binding:
            db.execute("INSERT INTO tab_networks VALUES(?,?,?)", (instance, owner, network))
        placement = owner
        owner = network or owner
        users = control("users", "list") or []
        user = next((u for u in users if u["name"] == username), None)
        if user is None:
            user = control("users", "create", username)
        db.execute("""CREATE TABLE IF NOT EXISTS nodes (
            instance TEXT PRIMARY KEY, owner TEXT NOT NULL, hostname TEXT NOT NULL UNIQUE,
            machine_key TEXT NOT NULL, node_key TEXT NOT NULL)""")
        row = db.execute("SELECT owner,hostname,machine_key,node_key FROM nodes WHERE instance=?",
                         (instance,)).fetchone()
        if network and not binding and row and row[0] == placement:
            # Move an older, per-tab node without reusing its private keys.
            for node in control("nodes", "list") or []:
                if node["user"]["name"] == controller_user(placement) and node["given_name"] == row[1]:
                    control("nodes", "delete", "--identifier", str(node["id"]), "--force")
            db.execute("DELETE FROM nodes WHERE instance=?", (instance,))
            row = None
        if row is None:
            hostname = name
            words = ("amber", "birch", "cedar", "coral", "fern", "jade", "lunar", "maple", "mist", "oak", "pine", "swift")
            while db.execute("SELECT 1 FROM nodes WHERE hostname=?", (hostname,)).fetchone():
                hostname = secrets.choice(words) + "-" + hostname
                if len(hostname) > 63:
                    hostname = secrets.choice(words) + "-" + name
            row = (owner, hostname, "privkey:" + secrets.token_hex(32), "privkey:" + secrets.token_hex(32))
            db.execute("INSERT INTO nodes VALUES(?,?,?,?,?)", (instance, *row))
            db.commit()
        if row[0] != owner:
            raise ValueError("instance ownership changed")
        key = control("preauthkeys", "create", "--user", str(user["id"]), "--expiration", "5m")
        return dict(server="http://100.111.58.95:8448", hostname=row[1], machineKey=row[2],
                    nodeKey=row[3], authKey=key["key"])


def main():
    os.umask(0o077)
    cmd = re.fullmatch(r"enroll ([a-f0-9]{64}) ([a-f0-9]{64})", os.getenv("SSH_ORIGINAL_COMMAND", ""))
    if not cmd or len(sys.argv) != 2:
        raise ValueError("invalid enrollment request")
    account, instance = cmd.groups()
    owner, name = authorize(sys.argv[1], account, instance)
    print(json.dumps(enroll(owner, instance, name)))


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        sys.exit("Enrollment refused (" + type(exc).__name__ + ")")
