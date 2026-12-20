#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"

url=
member=eza
release=eza-0.23.5
case "$2" in
    linux) target=aarch64-unknown-linux-musl; sum=9b980d3da1777cbead7910d35b789db01cf8e562cd9c8ebe8aec8ca137359667 ;;
    darwin) target=aarch64-apple-darwin; sum=15860aa0daa8f7271ca418a545f0d9f00aed234ec2568cd1e925b46eabdc126d ;;
    starnix)
        # The static musl build cannot start eza's listing thread pool on F25.
        # Use the glibc build without an external libgit2 dependency.
        target=aarch64-unknown-linux-gnu_no_libgit
        member=./eza
        url="https://github.com/eza-community/eza/releases/download/v0.23.5/eza_$target.tar.gz"
        sum=1c01b578b5bd3f23b7de5a4b41936cde20fb16ff16a03e63266317ac1eb821e0 ;;
    *) echo "unsupported eza platform: $2" >&2; exit 2 ;;
esac
archive="$vendor/downloads/$release-$target.tar.gz"
fetch_verified "${url:-https://github.com/cargo-bins/cargo-quickinstall/releases/download/$release/${archive##*/}}" "$archive" "$sum"
mkdir -p "$1/usr/local/bin"
tar -xzOf "$archive" "$member" > "$1/usr/local/bin/eza"
chmod 755 "$1/usr/local/bin/eza"
