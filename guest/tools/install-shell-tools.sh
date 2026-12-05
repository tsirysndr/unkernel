#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"

"$(dirname "$0")/install-eza.sh" "$1" "$2"

if [[ $2 == linux ]]; then
    mkdir -p "$1/etc/profile.d" "$1/etc/skel"
    install -m 755 "$(dirname "$0")/../lib/eza-alias.sh" "$1/etc/profile.d/kw-eza.sh"
    # Several distro bashrc files set their own ls alias after /etc/profile.
    hook='. /etc/profile.d/kw-eza.sh'
    for home in "$1/etc/skel" "$1/root" "$1/home/user"; do
        rc=$home/.bashrc
        [[ -d $home && ! -L $rc ]] || continue
        if ! grep -qxF "$hook" "$rc" 2>/dev/null; then
            printf '\n%s\n' "$hook" >> "$rc"
        fi
    done
fi

case "$2" in
    linux) target=aarch64-unknown-linux-musl; atuin_sum=00869644839922675c5ab9533a4a982bc0256d62d627f84b55ead35ebba4b911; sum=e45793bd38b9ef8aedfda080180a8e34a34ff09a66b0c01f4c610d7ef0ee1bf5 ;;
    darwin) target=aarch64-apple-darwin; atuin_sum=d339516ed61ea550b0bfd3c5376f54d1b33a76aadaa3afb8485720b9abdd1c97; sum=9839424d03dd917b1042f5a2382d23f8681d190542a3983c81a653265db3b1a8 ;;
    *) echo "unsupported shell tools platform: $2" >&2; exit 2 ;;
esac
archive="$vendor/downloads/zoxide-0.11.0-$target.tar.gz"
fetch_verified "https://github.com/ajeetdsouza/zoxide/releases/download/v0.11.0/${archive##*/}" "$archive" "$sum"
mkdir -p "$1/usr/local/bin"
tar -xzOf "$archive" zoxide > "$1/usr/local/bin/zoxide"
chmod 755 "$1/usr/local/bin/zoxide"
archive="$vendor/downloads/atuin-18.26.0-$target.tar.gz"
fetch_verified "https://github.com/atuinsh/atuin/releases/download/v18.26.0/atuin-$target.tar.gz" "$archive" "$atuin_sum"
tar -xzOf "$archive" "atuin-$target/atuin" > "$1/usr/local/bin/atuin"
chmod 755 "$1/usr/local/bin/atuin"
