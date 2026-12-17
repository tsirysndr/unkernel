#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Build a read-only OverlayFS lower from two immutable, already published images.
set -euo pipefail
base=$(realpath "${1:?base image}")
profile=$(realpath "${2:?full profile image}")
out=$(realpath -m "${3:?output layer}")
[[ ! -e $out ]]
work=$(mktemp -d "$(dirname "$out")/.profile.XXXXXX")
cleanup() {
    for dir in merged check profile base; do
        if mountpoint -q "$work/$dir"; then umount "$work/$dir" || return; fi
    done
    rm -rf "$work"
}
trap cleanup EXIT
mkdir -p "$work"/{base,profile,changes,check,merged}
erofsfuse -o ro "$base" "$work/base"
erofsfuse -o ro "$profile" "$work/profile"
[[ $(cat "$work/base/usr/lib/kw-distro") == "$(cat "$work/profile/usr/lib/kw-distro")" ]]
rsync -aHAX --checksum --no-times --numeric-ids --compare-dest="$work/base" "$work/profile/" "$work/changes/"
# A path that disappeared from the profile must stay hidden in the merged view.
python3 - "$work" <<'PY'
import os, stat, sys
from pathlib import Path
root = Path(sys.argv[1])
for parent, dirs, files in os.walk(root / "base"):
    path = Path(parent).relative_to(root / "base")
    for name in dirs[:] + files:
        target = root / "profile" / path / name
        if name in dirs and (target.is_symlink() or not target.is_dir()):
            dirs.remove(name)
        if not os.path.lexists(target):
            os.mknod(root / "changes" / path / name, stat.S_IFCHR, os.makedev(0, 0))
PY
mkfs.erofs --quiet -L kwprofile -zzstd,3 -C131072 "$work/layer.erofs" "$work/changes"
fsck.erofs "$work/layer.erofs"
erofsfuse -o ro "$work/layer.erofs" "$work/check"
mount -t overlay overlay -o "lowerdir=$work/check:$work/base" "$work/merged"
# Verify the filesystem that the guest will actually see, including deletions.
rsync -aHAXnci --no-times --delete --numeric-ids "$work/profile/" "$work/merged/" > "$work/diff"
if [[ -s $work/diff ]]; then head -30 "$work/diff" >&2; exit 1; fi
mv "$work/layer.erofs" "$out"
sha256sum "$out"
