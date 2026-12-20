#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Authorize a direct route using the gateway's live SSH and network records."""
import json
import os
import runpy
import sys

def allowed(status, env, broker):
    owner, instance = env["OWNER_FINGERPRINT"], env["INSTANCE_ID"]
    current, _ = broker["authorize"](env["WORKER_SLOT"], env["SSH_ACCOUNT"], instance)
    if current != owner or status.get("BackendState") != "Running":
        return False
    with broker["database"]("file:" + str(broker["STATE"] / "identities.sqlite3") + "?mode=ro", uri=True) as db:
        row = db.execute("SELECT hostname FROM nodes WHERE instance=? AND owner=?", (instance, owner)).fetchone()
    if not row:
        return False
    uid = status["Self"]["UserID"]
    if status["User"][str(uid)]["LoginName"] != broker["controller_user"](owner):
        return False
    return any(peer["ID"] == env["GUEST_ID"] and peer["UserID"] == uid
               and peer["DNSName"].split(".")[0] == row[0]
               and env["GUEST_IP"] in peer["TailscaleIPs"] and peer.get("Online")
               for peer in (status.get("Peer") or {}).values())

if __name__ == "__main__":
    try:
        authorized = allowed(json.load(sys.stdin), os.environ, runpy.run_path("/etc/unkernel-headscale/enroll.py"))
    except Exception as error:
        sys.exit("Tern route unavailable (" + type(error).__name__ + ")")
    sys.exit(0 if authorized else 1)
