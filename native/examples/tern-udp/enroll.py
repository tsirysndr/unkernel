#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Enroll one authenticated, running VM. Invoked by the gateway during Tern setup."""
import fcntl
import ipaddress
import json
import os
import re
import runpy
import subprocess
import sys
import tempfile
from pathlib import Path

CONFIG = Path("/etc/unkernel/tern-udp")
STATE = Path("/var/lib")


def write(path, data):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode="w") as f:
        f.write(data)
    os.replace(f.name, path)


def enroll(owner, account, instance):
    if not all(re.fullmatch("[a-f0-9]{64}", s) for s in (owner, account, instance)):
        raise ValueError("invalid identity")
    broker = runpy.run_path("/etc/unkernel-headscale/enroll.py")
    with broker["database"](broker["GATEWAY"], uri=True) as db:
        row = db.execute("SELECT slot FROM ssh_placements WHERE fingerprint=?", (account,)).fetchone()
    if not row or broker["authorize"](row[0], account, instance)[0] != owner:
        raise ValueError("placement mismatch")
    with broker["database"]("file:" + str(broker["STATE"] / "identities.sqlite3") + "?mode=ro", uri=True) as db:
        binding = db.execute("SELECT hostname FROM nodes WHERE owner=? AND instance=?", (owner, instance)).fetchone()
    if not binding:
        raise ValueError("missing private network")
    name = broker["controller_user"](owner)
    peers = [p for p in broker["control"]("nodes", "list") or []
             if p["user"]["name"] == name and p["given_name"] == binding[0] and p.get("online")]
    if len(peers) != 1:
        raise ValueError("guest peer is offline or ambiguous")
    peer = peers[0]
    target = next(str(ip) for addr in peer["ip_addresses"]
                  if (ip := ipaddress.ip_address(addr)).version == 4)
    route = dict(INSTANCE_ID=instance, SSH_ACCOUNT=account, WORKER_SLOT=row[0],
                 GUEST_ID=str(peer["id"]), GUEST_IP=target)
    unit = "u" + owner[:16]
    config = CONFIG / (unit + ".conf")
    routes = CONFIG / (unit + ".json")
    settings = dict(line.split("=", 1) for line in (CONFIG / "shared.env").read_text().splitlines() if line)
    address = ipaddress.IPv6Network(settings["PUBLIC_PREFIX"])[int(instance[-16:], 16)]
    with (CONFIG / ".enroll.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if config.exists() and "OWNER_FINGERPRINT=" + owner not in config.read_text().splitlines():
            raise ValueError("owner service collision")
        for path in CONFIG.glob("u*.json"):
            for r in json.loads(path.read_text()):
                if r["INSTANCE_ID"][-16:] == instance[-16:] and (path != routes or r["INSTANCE_ID"] != instance):
                    raise ValueError("public address collision")
        current = json.loads(routes.read_text()) if routes.exists() else []
        changed = route not in current
        if changed:
            keep = [r for r in current if r["SSH_ACCOUNT"] != account]
            if any(r["GUEST_IP"] == target for r in keep):
                raise ValueError("private address collision")
            write(routes, json.dumps(keep + [route], indent=2) + "\n")
        if not config.exists():
            settings.update(OWNER_ROUTES=str(routes), OWNER_FINGERPRINT=owner)
            write(config, "".join(f"{k}={v}\n" for k,v in settings.items()))
        service = "unkernel-tern-udp@" + unit
        state = STATE / ("unkernel-tern-udp-" + unit)
        state.mkdir(mode=0o700, exist_ok=True)
        resolver = Path("/etc/netns") / ("tern-" + unit)
        resolver.mkdir(parents=True, exist_ok=True)
        (resolver / "resolv.conf").write_text("nameserver 10.0.2.3\n")
        if not (state / "tailscaled.state").exists():
            auth = broker["control"]("preauthkeys", "create", "--user", str(peer["user"]["id"]), "--expiration", "5m")
            write(state / "authkey", auth["key"])
        subprocess.run(["systemctl", "enable", service], check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["systemctl", "restart" if changed else "start", service], check=True)
    return address


if __name__ == "__main__":
    os.umask(0o077)
    line = sys.stdin.buffer.readline(196)
    if len(line) != 195 or not line.endswith(b"\n"):
        raise ValueError("invalid enrollment request")
    print(enroll(*line.decode("ascii").split()))
