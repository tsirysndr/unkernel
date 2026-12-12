#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Release controller identities after a sandbox has been deleted."""
import fcntl
import sqlite3
import signal
from urllib.error import HTTPError

from enroll import GATEWAY, STATE, control, controller_user, network_bindings, worker_client


def prune():
    if not (STATE / "identities.sqlite3").exists():
        return
    with (STATE / "lock").open("a") as lock, sqlite3.connect(GATEWAY, uri=True) as gateway:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if gateway.execute("SELECT 1 FROM ssh_moves LIMIT 1").fetchone():
            return
        workers = gateway.execute("SELECT api,token,identity FROM ssh_workers").fetchall()
        if not workers:
            return
        present = set()
        for api, token, identity in workers:
            get = worker_client(api, token)
            if get("/v1/ssh-node")["id"] != identity:
                raise ValueError("worker identity changed")
            present.update(m["id"] for m in get("/v1/machines"))
        if gateway.execute("SELECT 1 FROM ssh_moves LIMIT 1").fetchone():
            return
        if gateway.execute("SELECT 1 FROM sqlite_master WHERE name='ssh_tabs'").fetchone():
            present.update(i for i, in gateway.execute("SELECT instance FROM ssh_tabs WHERE port IS NOT NULL"))
        nodes = {(n["user"]["name"], n["given_name"]): n for n in control("nodes", "list") or []}
        with sqlite3.connect(STATE / "identities.sqlite3") as db:
            network_bindings(db)
            for instance, owner, name in db.execute("SELECT instance,owner,hostname FROM nodes").fetchall():
                if instance.startswith("private-"):
                    slot, account, machine = instance.split("/")
                    route = gateway.execute("""SELECT w.port,w.token FROM ssh_private_workers w
                        JOIN ssh_placements p ON w.slot=p.slot WHERE w.slot=? AND p.fingerprint=? AND w.owner=?""",
                        (slot, account, owner)).fetchone()
                    if route:
                        # A customer-operated API must never hold the enrollment lock.
                        db.commit()
                        fcntl.flock(lock, fcntl.LOCK_UN)
                        try:
                            signal.alarm(8)
                            get = worker_client(f"http://127.0.0.1:{route[0]}", route[1], limit=65536)
                            guest = get("/v1/ssh-machines/"+account)
                            if guest["id"] == machine:
                                continue
                        except HTTPError as exc:
                            if exc.code != 404:
                                continue
                        except (OSError, ValueError, KeyError, TypeError):
                            continue
                        finally:
                            signal.alarm(0)
                            fcntl.flock(lock, fcntl.LOCK_EX)
                if instance in present:
                    continue
                node = nodes.get((controller_user(owner), name))
                if node:
                    if node.get("online"):
                        continue
                    control("nodes", "delete", "--identifier", str(node["id"]), "--force")
                db.execute("DELETE FROM nodes WHERE instance=?", (instance,))
                db.execute("DELETE FROM tab_networks WHERE instance=?", (instance,))


if __name__ == "__main__":
    def timed_out(*_):
        raise TimeoutError("private worker timed out")

    signal.signal(signal.SIGALRM, timed_out)
    prune()
