#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
out=$1
source "$root/guest/lib/env.sh"
source "$root/guest/lib/stage.sh"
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
"$cc" --target=aarch64-unknown-fuchsia -Wall -Wextra -ffreestanding -fPIC \
  -c "$here/network.c" -o "$tmp/network.o"
"$ld" -pie --hash-style=gnu --build-id -z max-page-size=4096 --dynamic-linker ld.so.1 \
  "$link/Scrt1.o" "$tmp/console.o" "$tmp/network.o" -L"$link" -lfdio -lzircon -lc -o "$tmp/console"
busybox="$root/vendor/downloads/busybox_1.37.0-6+b9_arm64.deb"
busybox_sha=38bc174119c9f1f07073d1dc28464b672eb0a1402fdee3022198e3138420e3a0
if [[ ! -f "$busybox" ]]; then
  curl -fsSL --retry 2 --max-filesize 453884 \
    "https://deb.debian.org/debian/pool/main/b/busybox/${busybox##*/}" -o "$tmp/busybox"
  echo "$busybox_sha  $tmp/busybox" | shasum -a 256 -c -
  mv "$tmp/busybox" "$busybox"
fi
echo "$busybox_sha  $busybox" | shasum -a 256 -c -
mkdir "$tmp/packages"
install_neofetch "$tmp/packages/console"
# F25 lists ctxt immediately after the cpuN records. btop 1.3.2 treats
# every record starting with c as another CPU, then parses ctxt as an ID.
btop_src="$root/vendor/downloads/btop_1.3.2.orig.tar.gz"
fetch_verified "https://deb.debian.org/debian/pool/main/b/btop/${btop_src##*/}" "$btop_src" \
  331d18488b1dc7f06cfa12cff909230816a24c57790ba3e8224b117e3f0ae03e
btop_bin="$out/btop-arm64"
if [[ ! -x "$btop_bin" || "$here/btop-proc-stat.patch" -nt "$btop_bin" || "$here/build.sh" -nt "$btop_bin" ]]; then
  mkdir "$tmp/btop"
  tar xzf "$btop_src" --strip-components=1 -C "$tmp/btop"
  (cd "$tmp/btop" && patch -p1 < "$here/btop-proc-stat.patch" && \
    zig c++ -target aarch64-linux-gnu.2.39 -O2 -s -std=c++20 -DFMT_CONSTEVAL= -DFMT_HEADER_ONLY \
    -Wno-deprecated-declarations -Wno-deprecated-literal-operator -Iinclude -Isrc \
    src/*.cpp src/linux/*.cpp -o btop)
  mv "$tmp/btop/btop" "$btop_bin"
fi
ln -s "$(abspath "$btop_bin")" "$tmp/packages/btop-arm64"
# F25 netstack and Starnix start their synthetic UTC clocks separately.
# Measure both ends in the guest process, keeping iputils flags and output.
printf '#!/bin/sh\nexec /usr/bin/ping -U "$@"\n' > "$tmp/packages/console/usr/local/bin/ping"
chmod 755 "$tmp/packages/console/usr/local/bin/ping"
rex="$root/vendor/downloads/rex-1.0.1-linux-arm64.tar.gz"
fetch_verified "https://blob.superlogical.com/download/rex/stable/fd6318a2a8b1aeb29f554dc25d55aaaa8febbdb0/rex-linux-arm64.tar.gz" "$rex" \
  8668f9a895c444e18c6df83094e290cdb920c5ae7cbc92eb4d3e12fc10d05cea
tar -xzOf "$rex" rex > "$tmp/packages/console/usr/local/bin/rex"
chmod 755 "$tmp/packages/console/usr/local/bin/rex"
ble="$root/vendor/downloads/ble-0.4.0-devel3-2.tar.xz"
fetch_verified "https://github.com/akinomyoga/ble.sh/releases/download/v0.4.0-devel3/${ble##*/}" "$ble" \
  bdcdcfff216495403adf82a701fe41675f64b64644dc77caabd3e015871ebd61
install -d "$tmp/packages/console/usr/local/share/blesh"
tar -xJf "$ble" --strip-components=1 -C "$tmp/packages/console/usr/local/share/blesh"
install -d "$tmp/packages/console/usr/local/sbin"
install -m 755 "$here/ifconfig" "$tmp/packages/console/usr/local/sbin/ifconfig"
printf 'export PATH="/usr/local/sbin:$PATH:/usr/sbin"\n' > "$tmp/packages/console/etc/profile.d/starnix-network-tools.sh"
printf '127.0.0.1 localhost\n::1 localhost\n' > "$tmp/packages/console/etc/hosts"
printf 'nameserver 10.0.2.3\n' > "$tmp/packages/console/etc/resolv.conf"
ln -s "$(abspath "$archive")" "$tmp/packages/rootfs.tar.gz"
while read -r digest member; do
  [[ $digest != \#* && -n $digest ]] || continue
  file="$root/vendor/downloads/debian-pool/debian/$member"
  if [[ ! -f "$file" ]]; then
    mkdir -p "$(dirname "$file")"
    curl -fsSL --retry 2 "https://deb.debian.org/debian/$member" -o "$tmp/download" ||
      curl -fsSL --retry 2 "https://snapshot.debian.org/archive/debian/$DEBIAN_LISTS_SNAPSHOT/$member" -o "$tmp/download"
    echo "$digest  $tmp/download" | shasum -a 256 -c -
    mv "$tmp/download" "$file"
  fi
  echo "$digest  $file" | shasum -a 256 -c -
  ln -s "$file" "$tmp/packages/${file##*/}"
done < "$here/packages"
COPYFILE_DISABLE=1 tar -chf "$tmp/packages.tar" -C "$tmp/packages" .
installer=${KW_PACKAGE_KERNEL:-"$root/js/unkernel.wasm"}
if [[ ! -f "$installer" && -z ${KW_PACKAGE_KERNEL:-} ]]; then
  installer="$out/package-kernel.wasm"
  expected=afc466ff6a95373c20806ca3f78def37481f80556c396cddfec0cf6cd9e80fae
  if [[ ! -f "$installer" || $(sha256_of "$installer") != "$expected" ]]; then
    curl -fsSL --retry 2 https://registry.npmjs.org/unkernel/-/unkernel-0.3.0-261202-b033dc7.tgz |
      tar -xzO package/dist/unkernel.wasm > "$tmp/kernel.wasm"
    echo "$expected  $tmp/kernel.wasm" | shasum -a 256 -c -
    mv "$tmp/kernel.wasm" "$installer"
  fi
fi
node --experimental-wasm-jspi "$here/install-packages.ts" "$installer" "$tmp/packages.tar" "$tmp/installed.tar.gz"
python3 "$here/image.py" "$out" "$tmp/installed.tar.gz" "$tmp/console" "$busybox"
