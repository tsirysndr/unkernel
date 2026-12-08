# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Index installed guest profiles without copying their immutable images."""
import hashlib
import json
import sys
from pathlib import Path

directory, destination = map(Path, sys.argv[1:3])
system = sys.argv[3]

def image(relative):
    digest = hashlib.sha256()
    with (directory / relative).open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return {"path": relative, "digest": digest.hexdigest()}

catalog = {}
if system == "linux":
    for guest in ("alpine debian nixos ubuntu fedora alma rocky arch gentoo opensuse slackware "
                  "codex claude opencode kiro hermes openclaw").split():
        for relative in (f"{guest}.erofs", f"profiles/{guest}.erofs"):
            if (directory / relative).is_file():
                catalog[guest] = {**image(relative), "system": system}
                break
else:
    root = {"xnu": "root-apfs.img", "zircon": "debian.zbi"}.get(system, f"{system}.img")
    profile = {**image(root), "system": system}
    if system == "xnu":
        from uuid import UUID
        profile["uuid"] = str(UUID((directory / (root + ".uuid")).read_text().strip())).upper()
        profile["kexts"] = image("kexts.kwkc")
    catalog[system] = profile
if not catalog:
    sys.exit(f"No installed guest images in {directory}")
destination.write_text(json.dumps(catalog))
