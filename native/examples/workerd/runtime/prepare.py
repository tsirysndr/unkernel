#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Configure the pinned workerd source checkout with Unkernel's secondary CPU host."""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

here = Path(__file__).resolve().parent
checkout = Path(sys.argv[1]).resolve()
revision = subprocess.check_output(["git", "-C", checkout, "rev-parse", "HEAD"], text=True).strip()
if revision != "39a8328857fc2ae9eee64e9f8301861d4098cab8":
    sys.exit("Expected workerd v1.20261207.1")
api = checkout / "src/workerd/api"
apply = ["git", "-C", checkout, "apply"]
for patch in sorted((here / "patches").glob("*.patch")):
    if subprocess.run([*apply, "--reverse", "--check", patch], stderr=subprocess.DEVNULL).returncode:
        subprocess.run([*apply, "--check", patch], check=True)
        subprocess.run([*apply, patch], check=True)
with tempfile.TemporaryDirectory() as directory:
    bundle = Path(directory) / "cpu.js"
    subprocess.run(["bun", "build", here / "cpu-entry.js", "--target=browser", "--format=iife",
                    "--outfile", bundle], cwd=here.parents[3], check=True)
    script = (here / "cpu-globals.js").read_text() + "\n" + bundle.read_text()
    (api / "unkernel-cpu-js.inc").write_text("\n".join(json.dumps(line) for line in script.splitlines(True)) + "\n")
