#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Gentoo's stage3 builds Bash without dlopen. Supply a plugin-capable interactive
# shell alongside it, leaving the Portage-owned executable available to scripts.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?image root required}
case ${2:?architecture required} in
    aarch64) arch=arm64; sum=e26268decd1b2451d93598f9c4e27d72286c48cc87313c151da2d1a820eae782 ;;
    x86_64) arch=amd64; sum=bb61e2fdccf5dfb4955e21dc670172e858eebe4659bb9073e3020dbf74fb165e ;;
    *) exit 2 ;;
esac
pkg=bash_5.3-4+b1_$arch.deb
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch_verified "https://deb.debian.org/debian/pool/main/b/bash/$pkg" "$work/$pkg" "$sum"
ar p "$work/$pkg" data.tar.xz | tar -xJf - -C "$work" ./usr/bin/bash ./usr/share/doc/bash/copyright
mkdir -p "$dest/usr/local/bin" "$dest/usr/local/share/doc/unkernel-bash"
install -m 755 "$work/usr/bin/bash" "$dest/usr/local/bin/bash"
install -m 644 "$work/usr/share/doc/bash/copyright" "$dest/usr/local/share/doc/unkernel-bash/copyright"
