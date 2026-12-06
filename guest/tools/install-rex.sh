#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"

dest=$1
target=$2
# The macOS signature covers the helper bundle's Info.plist and resources.
if [[ "$target" == darwin-arm64 ]]; then
    dmg="$vendor/downloads/rex-macos-2275.dmg"
    fetch_verified https://dl.superlogical.com/public/rex-app/stable/Rex-1.0.0-2275.dmg "$dmg" \
        6c3919eec1b5cca825a98fcbbcc49369d9663ae091cf3ec81db4a14d40a46dbd
    mnt=$(mktemp -d)
    trap 'rmdir "$mnt"' EXIT
    hdiutil attach -quiet -readonly -nobrowse -mountpoint "$mnt" "$dmg"
    trap 'hdiutil detach -quiet "$mnt" && rmdir "$mnt"' EXIT
    helper="Rex Server.rex"
    src="$mnt/Rex.app/Contents/Helpers/$helper"
    libexec="$dest/usr/local/libexec/rex-2275"
    lipo "$src/Contents/MacOS/rex" -verify_arch arm64
    codesign --verify "$src"
    mkdir -p "$libexec" "$dest/usr/local/bin"
    ditto "$src" "$libexec/$helper"
    codesign --verify "$libexec/$helper"
    ln -sf "../libexec/rex-2275/$helper/Contents/MacOS/rex" "$dest/usr/local/bin/rex"
    exit 0
fi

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
if [[ $target == freebsd-arm64 ]]; then
    install -d "$dest/usr/local/libexec"
    install -m 755 "$root/guest/tools/rex-freebsd-health.sh" "$dest/usr/local/libexec/rex-health"
    mv "$tmp" "$dest/usr/local/libexec/rex"
    install -m 755 "$root/guest/tools/rex-freebsd.sh" "$dest/usr/local/bin/rex"
else
    need_zig
    install -d "$dest/usr/local/libexec"
    mv "$tmp" "$dest/usr/local/libexec/rex-linux"
    "$zig" cc -target aarch64-linux-musl -static -Os -s -pthread "$root/guest/src/rex-linux.c" -o "$dest/usr/local/bin/rex"
fi
