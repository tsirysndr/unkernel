#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"

dest=$1
target=$2
case "$target" in
	linux-arm64) sum=8668f9a895c444e18c6df83094e290cdb920c5ae7cbc92eb4d3e12fc10d05cea ;;
	linux-arm64-musl) sum=771ed5ca4d622cea9b92ad0d7e68a16f56248ad558dc9ec18f15a560b9537d49 ;;
	freebsd-arm64) sum=29d0b7b383cf271a5c5f59206db1dbadbcc6db0b4c8a8b28aee243f47c4cba5e ;;
	*) echo "unsupported Rex target: $target" >&2; exit 2 ;;
esac
revision=fd6318a2a8b1aeb29f554dc25d55aaaa8febbdb0
archive="$vendor/downloads/rex-1.0.1-$target.tar.gz"
fetch_verified "https://blob.superlogical.com/download/rex/stable/$revision/rex-$target.tar.gz" "$archive" "$sum"
mkdir -p "$dest/usr/local/bin"
tmp=$(mktemp "$dest/usr/local/bin/.rex.XXXXXX")
trap 'rm -f "$tmp"' EXIT
tar -xzOf "$archive" rex > "$tmp"
chmod 755 "$tmp"
mv "$tmp" "$dest/usr/local/bin/rex"
