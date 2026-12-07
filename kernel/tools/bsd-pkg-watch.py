#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Bound a provisioning boot even when the guest blocks Node's event loop."""
import os
from pathlib import Path
import subprocess
import sys
import time


def run(log, idle_limit, wall_limit, command):
    start = last_output = time.monotonic()
    size = 0
    with log.open("wb") as output, subprocess.Popen(
        command, stdin=subprocess.DEVNULL, stdout=output, stderr=subprocess.STDOUT
    ) as guest:
        try:
            while True:
                try:
                    return guest.wait(timeout=min(5, idle_limit, wall_limit))
                except subprocess.TimeoutExpired:
                    now = time.monotonic()
                    new_size = os.fstat(output.fileno()).st_size
                    if new_size != size:
                        size, last_output = new_size, now
                    if now - last_output >= idle_limit or now - start >= wall_limit:
                        print(f"{log.parent.name} provisioning timed out after {now-start:.0f}s "
                              f"({now-last_output:.0f}s without guest output)", file=sys.stderr)
                        return 124
        finally:
            if guest.poll() is None:
                guest.kill()


if __name__ == "__main__":
    sys.exit(run(Path(sys.argv[1]), int(sys.argv[2]), int(sys.argv[3]), sys.argv[4:]))
