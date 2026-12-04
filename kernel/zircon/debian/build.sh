#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out=$1
source "$root/guest/distro/debian/pins.sh"
mkdir -p "$out" "$root/vendor/downloads"
tmp=$(mktemp -d "$out/debian.XXXXXX")
trap 'rm -rf "$tmp"' EXIT
archive=${DEBIAN_TARBALL:-"$root/vendor/downloads/$DEBIAN_TARBALL_NAME"}
if [[ ! -f "$archive" && -z ${DEBIAN_TARBALL:-} ]]; then
  curl -fsSL --retry 2 "$DEBIAN_URL" -o "$tmp/rootfs"
  echo "$DEBIAN_SHA256  $tmp/rootfs" | shasum -a 256 -c -
  mv "$tmp/rootfs" "$archive"
fi
echo "$DEBIAN_SHA256  $archive" | shasum -a 256 -c -
"$root/kernel/zircon.sh" starnix-zbi
link="$out/sdk-link"
python3 "$here/sdk-link.py" "$link"
cc=${CC:-clang}
ld=${ELF_LD:-ld.lld}
if [[ $(uname -s) == Darwin ]]; then
  cc=${CC:-$(brew --prefix llvm@22)/bin/clang}
  ld=${ELF_LD:-$(brew --prefix lld@22)/bin/ld.lld}
fi
"$cc" --target=aarch64-unknown-fuchsia -Wall -Wextra -ffreestanding -fPIC \
  -c "$here/console.c" -o "$tmp/console.o"
"$ld" -pie --hash-style=gnu --build-id -z max-page-size=4096 --dynamic-linker ld.so.1 \
  "$link/Scrt1.o" "$tmp/console.o" -L"$link" -lfdio -lzircon -lc -o "$tmp/console"
busybox="$root/vendor/downloads/busybox_1.37.0-6+b9_arm64.deb"
busybox_sha=38bc174119c9f1f07073d1dc28464b672eb0a1402fdee3022198e3138420e3a0
if [[ ! -f "$busybox" ]]; then
  curl -fsSL --retry 2 --max-filesize 453884 \
    "https://deb.debian.org/debian/pool/main/b/busybox/${busybox##*/}" -o "$tmp/busybox"
  echo "$busybox_sha  $tmp/busybox" | shasum -a 256 -c -
  mv "$tmp/busybox" "$busybox"
fi
echo "$busybox_sha  $busybox" | shasum -a 256 -c -
python3 "$here/image.py" "$out" "$archive" "$tmp/console" "$busybox"
