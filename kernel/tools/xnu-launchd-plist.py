#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""The XNU guest's launchd cache (/System/Library/xpc/launchd.plist).

launchd starts the system's daemons from this cache, which on macOS lists
all 800-odd of them. The guest (kernel/tools/xnu-rootfs.sh) has no GUI,
IOKit drivers or most services, so this keeps the jobs named in LABELS from
this Mac's cache, copies their plists into the image, and adds the jobs of
the plists given (the console getty).

usage: xnu-launchd-plist.py OUT JOB.plist... -- LABEL...
"""
import os
import plistlib
import shutil
import sys

out = sys.argv[1]
rest = sys.argv[2:]
sep = rest.index("--")
jobs, labels = rest[:sep], set(rest[sep + 1:])

host = plistlib.load(open("/System/Library/xpc/launchd.plist", "rb"))
daemons = {}
for path, job in host.get("LaunchDaemons", {}).items():
    if job.get("Label") in labels:
        daemons[path] = job
for path in jobs:
    job = plistlib.load(open(path, "rb"))
    daemons["/System/Library/LaunchDaemons/" + job["Label"] + ".plist"] = job
missing = labels - {j.get("Label") for j in daemons.values()}
if missing:
    sys.exit(f"not in this Mac's launchd cache: {', '.join(sorted(missing))}")
# The kept jobs' plists on disk too, where the cache says they are (launchd
# checks them; a label need not match its file's name: mDNSResponder's is
# com.apple.mDNSResponder.reloaded).
suffix = "/System/Library/xpc/launchd.plist"
root = out[:-len(suffix)] if out.endswith(suffix) else None
if root:
    for path in daemons:
        if os.path.isfile(path) and not os.path.exists(root + path):
            os.makedirs(os.path.dirname(root + path), exist_ok=True)
            shutil.copyfile(path, root + path)  # (not the flags: SIP's restricted)
            os.chmod(root + path, 0o644)
cache = {
    "LaunchDaemons": daemons,
    "AppExtensions": {},
    "AppRemovalServices": {},
    "VersionNumber": host.get("VersionNumber", 1),
}
with open(out, "wb") as f:
    plistlib.dump(cache, f, fmt=plistlib.FMT_BINARY)
print(f"{out}: {len(daemons)} jobs")
