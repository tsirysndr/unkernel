#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"

url=
member=eza
release=eza-0.23.5
case "$2" in
    linux) target=aarch64-unknown-linux-musl; sum=7c52bebf50dbcaf7e55159779013d9bbb862a74d86f28b64038c210b335b8f4d ;;
    darwin) target=aarch64-apple-darwin; sum=c351f9506f6e30a8efb61701afc2313986004b8813c466c0f8b947db1ae891e9 ;;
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
