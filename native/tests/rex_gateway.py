#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Run a short-lived terminal command through each supplied Rex SSH URL."""
import argparse
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--rex", default="rex", help="Rex CLI executable")
parser.add_argument("urls", nargs="+", metavar="ssh://user@host")
parser.add_argument("--session", action="append", help="explicit session for each URL, in order")
options = parser.parse_args()
if options.session and len(options.session) != len(options.urls):
    parser.error("supply one --session per URL")


def check(target):
    url, session = target
    # A distinctive child exit code proves both target resolution and a real
    # terminal worked. The temporary tab closes when the command exits.
    selected = ["-s", session] if session else []
    command = [options.rex, "--timeout", "180s", "-S", url, "run", *selected,
               "--focus=false", "--shell=none", "--wait", "--", "/bin/sh",
               "-c", "exit 23"]
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=210)
    except subprocess.TimeoutExpired:
        print(f"{url} timed out", flush=True)
        return False
    if result.returncode == 23 and result.stdout.strip():
        print(f"{url} terminal passed", flush=True)
        return True
    print(f"{url} failed ({result.returncode}): {result.stderr.strip()}", flush=True)
    return False


with ThreadPoolExecutor(max_workers=4) as pool:
    results = list(pool.map(check, zip(options.urls, options.session or [None] * len(options.urls))))
sys.exit(0 if all(results) else 1)
