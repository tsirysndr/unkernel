# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Restricted SSH command on the APFS disk provider. No shell or raw disk access."""
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile

directory = Path(sys.argv[1]).resolve()
owner = sys.argv[2]
words = os.environ.get("SSH_ORIGINAL_COMMAND", "").split()
if len(words) not in (3, 4) or not all(re.fullmatch("[0-9a-f]{64}", s) for s in words[1:]):
    sys.exit("invalid recovery request")
op, disk, instance = words[:3]
with sqlite3.connect(f"file:{directory}/volumes.sqlite?mode=ro", uri=True) as db:
    row = db.execute("SELECT lease FROM volumes WHERE id=? AND instance=? AND owner=?",
                     (disk, instance, owner)).fetchone()
    if row is None:
        sys.exit("assignment changed")
    lease = row[0]
    generation = hashlib.sha256(lease.encode()).hexdigest() if lease else None
    if op == "status" and len(words) == 3:
        print(json.dumps({"generation": generation}))
        sys.exit(0)
    if op != "release" or len(words) != 4 or (lease and words[3] != generation):
        sys.exit("writer changed")

    # Ask the actual provider to drain and flush. An ambiguous write fences
    # the volume; never clear a lease directly in SQLite.
    if lease:
        processes = subprocess.check_output(["ps", "ax", "-o", "command="], text=True)
        sock, = [line.split(" resources ", 1)[1].split()[0] for line in processes.splitlines()
                 if "host.js resources /" in line and f" {directory.parent}/state " in line]
        body = dict(op="release", instance=instance, owner=owner, disk=disk, lease=lease)
        subprocess.run(["curl", "-fsS", "--max-time", "60", "--unix-socket", sock,
                        "-H", "Content-Type: application/json", "--data-binary", "@-",
                        "http://localhost/volumes/peer"], input=json.dumps(body), text=True, check=True)
    if db.execute("SELECT lease FROM volumes WHERE id=? AND instance=? AND owner=?",
                  (disk, instance, owner)).fetchone() != (None,):
        sys.exit("writer still held")

    image = directory / (disk + ".raw")
    if subprocess.run(["/usr/sbin/lsof", "-t", str(image)], stdout=subprocess.DEVNULL).returncode != 1:
        sys.exit("disk still open")
    backups = directory.parent / "wake-recovery"
    backups.mkdir(mode=0o700, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=backups) as tmp:
        clone = Path(tmp) / image.name
        subprocess.run(["/bin/cp", "-c", "-p", str(image), str(clone)], check=True)
        os.replace(clone, backups / image.name)
    print(json.dumps({"released": True}))
