#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Gentoo's stage3 builds Bash without dlopen. Supply a plugin-capable interactive
# shell alongside it, leaving the Portage-owned executable available to scripts.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?image root required}
case ${2:?architecture required} in
    aarch64) arch=arm64; loader=/lib/ld-linux-aarch64.so.1
        term_sum=2a747f7fff3c2347c357387a7133df997410f07ba1b1df1a1461a97bd7fbc2fc; sum=e26268decd1b2451d93598f9c4e27d72286c48cc87313c151da2d1a820eae782 ;;
    x86_64) arch=amd64; loader=/lib64/ld-linux-x86-64.so.2
        term_sum=8b9f6a7983e9418564e48a627518de4c03917b56efe68d7f3e93bd8fffa1cc10; sum=bb61e2fdccf5dfb4955e21dc670172e858eebe4659bb9073e3020dbf74fb165e ;;
    *) exit 2 ;;
esac
pkg=bash_5.3-4+b1_$arch.deb
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch_verified "https://deb.debian.org/debian/pool/main/b/bash/$pkg" "$work/$pkg" "$sum"
ar p "$work/$pkg" data.tar.xz | tar -xJf - -C "$work" ./usr/bin/bash ./usr/share/doc/bash/copyright
pkg=libtinfo6_6.5+20250216-2_$arch.deb
fetch_verified "https://deb.debian.org/debian/pool/main/n/ncurses/$pkg" "$work/$pkg" "$term_sum"
term=usr/lib/$2-linux-gnu/libtinfo.so.6.5
ar p "$work/$pkg" data.tar.xz | tar -xJf - -C "$work" "./$term" ./usr/share/doc/libtinfo6/copyright
private=/usr/local/lib/unkernel-bash
mkdir -p "$dest/usr/local/bin" "$dest$private" "$dest/usr/local/share/doc/unkernel-bash"
install -m 755 "$work/usr/bin/bash" "$dest$private/bash"
install -m 644 "$work/$term" "$dest$private/libtinfo.so.6"
install -m 644 "$work/usr/share/doc/bash/copyright" "$dest/usr/local/share/doc/unkernel-bash/copyright"
install -m 644 "$work/usr/share/doc/libtinfo6/copyright" "$dest/usr/local/share/doc/unkernel-bash/libtinfo-copyright"
cat >"$work/launch" <<SH
#!/bin/sh
exec $loader --library-path $private --argv0 /usr/local/bin/bash $private/bash "\$@"
SH
install -m 755 "$work/launch" "$dest/usr/local/bin/bash"
