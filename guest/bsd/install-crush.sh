#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# With no arguments, install into the running BSD guest.
set -eu

dest=${1:-/}
os=${2:-$(uname -s | tr '[:upper:]' '[:lower:]')}
arch=${3:-$(uname -p)}
version=1.0.0
case "$arch" in
    aarch64|arm64) arch=arm64 ;;
    amd64|x86_64) arch=x86_64 ;;
esac
case "$os/$arch" in
    freebsd/arm64) os=Freebsd; sum=20ee4ebd9a1640a415705e10286d8a216063571458c9088513f8ed970db1c20c ;;
    freebsd/x86_64) os=Freebsd; sum=9c7fd60efc1dbd61a63bc9a5712a2f8897a7f8f3c9a31307b3251c1d27ce7352 ;;
    netbsd/arm64) os=Netbsd; sum=93bca0dedf1b2ea86598d55e0464b4cc9c2452c0f64ce1cd57704de40c5daf5d ;;
    netbsd/x86_64) os=Netbsd; sum=76286a427e9e964cda81456337b01aa98367e9a40ff014c2887766c9d606ff45 ;;
    openbsd/arm64) os=Openbsd; sum=863941ce210bbddaf1a43f3c2e0ac477fe73fd6aab46f571d00b016ad525ad5c ;;
    *) echo "Unsupported Crush target: $os/$arch" >&2; exit 2 ;;
esac

prefix=${dest%/}/usr/local
docs=$prefix/share/doc/crush
mkdir -p "$prefix/bin" "$docs"
tmp=$(mktemp -d "$prefix/.crush.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
dir=crush_${version}_${os}_$arch
archive=${4:-$tmp/$dir.tar.gz}
if [ "$#" -lt 4 ]; then
    url=https://github.com/charmbracelet/crush/releases/download/v$version/$dir.tar.gz
    if command -v curl >/dev/null 2>&1; then
        curl -fLsS --retry 2 --connect-timeout 15 --max-time 240 "$url" -o "$archive"
    elif [ "$os" = Freebsd ]; then
        fetch -q -T 60 -o "$archive" "$url"
    else
        ftp -o "$archive" "$url"
    fi
fi
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$archive")
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$archive")
elif [ "$os" = Netbsd ]; then
    actual=$(cksum -a SHA256 -q "$archive")
else
    actual=$(sha256 -q "$archive")
fi
[ "${actual%% *}" = "$sum" ] || { echo "Crush archive checksum mismatch" >&2; exit 1; }
tar -xzf "$archive" -C "$tmp" "$dir/crush" "$dir/LICENSE.md"
test -s "$tmp/$dir/crush"
test -s "$tmp/$dir/LICENSE.md"
chmod 755 "$tmp/$dir/crush"
chmod 644 "$tmp/$dir/LICENSE.md"
mv -f "$tmp/$dir/LICENSE.md" "$docs/LICENSE.md"
mv -f "$tmp/$dir/crush" "$prefix/bin/crush"
