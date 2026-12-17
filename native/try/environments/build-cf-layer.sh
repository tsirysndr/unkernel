#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
out=$(realpath -m "${1:?output EROFS path}")
[[ ! -e $out ]]
work=$(mktemp -d "$(dirname "$out")/.cf.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir "$work/root"
"$(dirname "$0")/install-cf.sh" "$work/root"
mkfs.erofs --quiet -L kwprofile -zzstd,3 -C131072 "$work/cf.erofs" "$work/root"
fsck.erofs "$work/cf.erofs"
mv "$work/cf.erofs" "$out"
