#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Publish worker coverage and observed allocations for the public welcome page."""
from concurrent.futures import ThreadPoolExecutor
from urllib.error import HTTPError
from urllib.parse import urlsplit
from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import re
import sqlite3
import sys
import tempfile
import time
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


ACTIVE = {"starting", "running", "paused", "stopping"}
PROBE_ERRORS = (OSError, http.client.HTTPException, ValueError, KeyError, TypeError)


def get(worker, path):
    origin, identity, token = worker
    client = build_opener(ProxyHandler({}), NoRedirect())
    request = Request(origin.rstrip("/") + path, headers={
        "Authorization": "Bearer " + (token or os.environ["UNKERNEL_API_TOKEN"]),
        "X-Unkernel-Node": identity,
    })
    with client.open(request, timeout=4) as response:
        return json.load(response)


def inventory(worker):
    node = get(worker, "/v1/ssh-node")
    if node["id"] != worker[1]:
        raise ValueError("worker identity changed")
    try:
        return get(worker, "/v1/machines"), []
    except HTTPError as error:
        if error.code != 404:
            raise
    keys = set(node["keys"])
    if not all(re.fullmatch("[0-9a-f]{64}", key) for key in keys):
        raise ValueError("invalid machine owner")
    return [], keys


def guest_status(worker, key):
    try:
        return get(worker, "/v1/ssh-machines/" + key)
    except HTTPError as error:
        # Pending imports and accounts removed since the inventory have no visible instance.
        if error.code == 404 and json.load(error) == {"error": "unknown owner"}:
            return {"state": None}
        raise


def main():
    with closing(sqlite3.connect("file:/var/lib/unkernel-gateway/gateway.sqlite3?mode=ro", uri=True)) as db:
        workers = db.execute("SELECT api,identity,token FROM ssh_workers").fetchall()
    hosts = {urlsplit(worker[0]).hostname for worker in workers}
    if not hosts:
        raise ValueError("no registered workers")
    responding = set()
    complete = True
    machines = cpus = memory = 0

    def count(machine):
        nonlocal machines, cpus, memory
        if machine["state"] in ACTIVE:
            spec = machine.get("metadata", machine)
            cpu, mib = int(spec["cpus"]), int(spec["memory_mib"])
            if cpu < 1 or mib < 1:
                raise ValueError("invalid allocation")
            machines += 1
            cpus += cpu
            memory += mib

    with ThreadPoolExecutor(max_workers=32) as pool:
        nodes = [(w, pool.submit(inventory, w)) for w in workers]
        guests = []
        for worker, probe in nodes:
            try:
                listed, keys = probe.result()
                for machine in listed:
                    count(machine)
                responding.add(urlsplit(worker[0]).hostname)
                guests.extend((worker, pool.submit(guest_status, worker, key)) for key in keys)
            except PROBE_ERRORS as exc:
                complete = False
                print(f"Inventory {worker[1]}: {type(exc).__name__}", file=sys.stderr)
        for worker, probe in guests:
            try:
                count(probe.result())
            except PROBE_ERRORS as exc:
                complete = False
                print(f"Allocation {worker[1]}: {type(exc).__name__}", file=sys.stderr)
    directory = Path(os.environ["RUNTIME_DIRECTORY"])
    with tempfile.NamedTemporaryFile(mode="w", dir=directory, delete=False) as out:
        print(int(time.time()), len(hosts), machines, cpus, memory, len(responding), int(complete), file=out)
        os.fchmod(out.fileno(), 0o644)
    os.replace(out.name, directory / "allocations")


if __name__ == "__main__":
    main()
