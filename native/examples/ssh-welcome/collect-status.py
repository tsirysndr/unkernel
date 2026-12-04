#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Publish worker coverage and observed allocations for the public welcome page."""
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
import os
from pathlib import Path
import sqlite3
import sys
import tempfile
import time
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def allocation(worker):
    origin, identity, token = worker
    client = build_opener(ProxyHandler({}), NoRedirect())

    def get(path):
        request = Request(origin.rstrip("/") + path, headers={
            "Authorization": "Bearer " + (token or os.environ["UNKERNEL_API_TOKEN"])
        })
        with client.open(request, timeout=5) as response:
            return json.load(response)

    if get("/v1/ssh-node")["id"] != identity:
        raise ValueError("worker identity changed")
    active = [m["metadata"] for m in get("/v1/machines")
              if m["state"] in ("starting", "running", "paused", "stopping")]
    return len(active), sum(m["cpus"] for m in active), sum(m["memory_mib"] for m in active)


def main():
    with sqlite3.connect("file:/var/lib/unkernel-gateway/gateway.sqlite3?mode=ro", uri=True) as db:
        workers = db.execute("SELECT api,identity,token FROM ssh_workers").fetchall()
    if not workers:
        raise ValueError("no registered workers")
    with ThreadPoolExecutor(max_workers=min(8, len(workers))) as pool:
        probes = [(w[1], pool.submit(allocation, w)) for w in workers]
        samples = []
        for identity, probe in probes:
            try:
                samples.append(probe.result())
            except (OSError, http.client.HTTPException, ValueError, KeyError, TypeError) as exc:
                print(f"Skipping worker {identity}: {type(exc).__name__}", file=sys.stderr)
    machines, cpus, memory = (sum(values) for values in zip((0, 0, 0), *samples))
    directory = Path(os.environ["RUNTIME_DIRECTORY"])
    with tempfile.NamedTemporaryFile(mode="w", dir=directory, delete=False) as out:
        print(int(time.time()), len(workers), machines, cpus, memory, len(samples), file=out)
        os.fchmod(out.fileno(), 0o644)
    os.replace(out.name, directory / "allocations")


if __name__ == "__main__":
    main()
