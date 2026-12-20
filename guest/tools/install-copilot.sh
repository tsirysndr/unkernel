#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Install the standalone GitHub CLI companion for the guest architecture.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?guest root required}
arch=${2:?guest architecture required}
platform=${3:?expected glibc, musl or nixos}
cache=${4:-"$vendor/downloads/copilot"}
version=1.0.129
case "$arch:$platform" in
    aarch64:glibc|aarch64:nixos|aarch64:musl) asset=linux-arm64; sum=cf54443fc1a324fa72eb1a5a94f22f622252b54bf43af7c9d8e892f155ea6701 ;;
    x86_64:glibc|x86_64:nixos) asset=linux-x64; sum=b505a3226876543e5f24a20fe00916b80ece8d349a78e7ab6d37dcb368bddf87 ;;
    x86_64:musl) asset=linuxmusl-x64; sum=e89a2420568d3596f476c25b6093ff9fce313635bb0c38c2be1f82872f4646c3 ;;
    *) echo "unsupported Copilot target: $arch/$platform" >&2; exit 2 ;;
esac
bin=$dest/usr/local/bin
mkdir -p "$cache" "$bin"
tmp=$(mktemp -d "$cache/.copilot.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
expanded=false
if [[ $arch == aarch64 && $platform != glibc ]]; then
    expanded=true
    node=${COPILOT_NODE:?private Node path required}
    test -x "$dest$node"
    archive=$cache/github-copilot-$version-linux-arm64.tgz
    sum=26510b318f3d260f31f11140ad18b2d6e9f8819e369793cca3c25d1f52c53b58
    file=${archive##*/}
else
    archive=$cache/copilot-$version-$asset.tar.gz
    file=copilot-$asset.tar.gz
fi
if [[ ! -f $archive || $(sha256_of "$archive") != "$sum" ]]; then
    fetch_verified "https://github.com/github/copilot-cli/releases/download/v$version/$file" "$tmp/download" "$sum"
    mv -f "$tmp/download" "$archive"
fi
if ! $expanded; then tar -xzf "$archive" -C "$tmp" copilot; fi
if [[ $platform == nixos || ( $platform == musl && $arch == aarch64 ) ]]; then
    # The executable relaunches itself. Give it a real ELF interpreter and
    # preserve the offsets of its embedded application when changing PT_INTERP.
    case "$arch" in
        aarch64) old=/lib/ld-linux-aarch64.so.1 ;;
        x86_64) old=/lib64/ld-linux-x86-64.so.2 ;;
    esac
    runtime=${COPILOT_GLIBC_DIR:-/usr/local/libexec/unkernel-coding-agents/lib}
    test -f "$dest$runtime/${old##*/}"
    private=/usr/local/libexec/copilot
    short=/usr/local/lib/ld-linux-cp
    mkdir -p "$dest$private/lib" "$dest/usr/local/lib"
    case "$arch" in
        aarch64) deb_arch=arm64; ssl_sum=4b4eaf64e5c5eccbbd561f30620f4e37e66b32de0cde5f90c7c44f5c2a42fc56 ;;
        x86_64) deb_arch=amd64; ssl_sum=0637cf06d62cb22ef7b285b2e9b43a2ad6c27efcd6cc477e4b17115ded573031 ;;
    esac
    deb=libssl3t64_3.5.10-1~deb13u1_$deb_arch.deb
    fetch_verified "https://deb.debian.org/debian/pool/main/o/openssl/$deb" "$tmp/$deb" "$ssl_sum"
    ar p "$tmp/$deb" data.tar.xz | tar -xJf - -C "$tmp" "./usr/lib/$arch-linux-gnu/libssl.so.3" "./usr/lib/$arch-linux-gnu/libcrypto.so.3" ./usr/share/doc/libssl3t64/copyright
    install -m 644 "$tmp/usr/lib/$arch-linux-gnu/"*.so.3 "$dest$private/lib/"
    install -m 644 "$tmp/usr/share/doc/libssl3t64/copyright" "$dest$private/lib/COPYRIGHT"
    if $expanded; then
        mkdir -p "$dest$private/app"
        tar -xzf "$archive" --strip-components=1 -C "$dest$private/app"
        # This Node uses private glibc even when the guest's ldd describes musl.
        python3 - "$dest$private/app" <<'PYTHON'
from pathlib import Path
import sys
for script in Path(sys.argv[1]).glob("*.js"):
    data = script.read_bytes()
    if b'"/usr/bin/ldd"' in data:
        script.write_bytes(data.replace(b'"/usr/bin/ldd"', b'"/usr/local/libexec/copilot/lib/ldd"'))
PYTHON
        cat >"$tmp/launcher" <<EOF
#!/bin/sh
export LD_LIBRARY_PATH="$private/lib\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}"
exec "$node" "$private/app/index.js" "\$@"
EOF
        install -m 755 "$tmp/launcher" "$bin/copilot"
        exit 0
    fi
    ln -sfn "$runtime/${old##*/}" "$dest$short"
    python3 - "$tmp/copilot" "$old" "$short" <<'PY'
import mmap, struct, sys
with open(sys.argv[1], "r+b") as f, mmap.mmap(f.fileno(), 0) as elf:
    assert elf[:6] == b"\x7fELF\x02\x01"
    phoff, = struct.unpack_from("<Q", elf, 32)
    stride, count = struct.unpack_from("<HH", elf, 54)
    for i in range(count):
        kind, _, offset, _, _, size = struct.unpack_from("<IIQQQQ", elf, phoff + i * stride)
        if kind == 3:  # PT_INTERP
            new = sys.argv[3].encode() + b"\0"
            assert elf[offset:offset + size].rstrip(b"\0") == sys.argv[2].encode() and len(new) <= size
            elf[offset:offset + size] = new.ljust(size, b"\0")
            break
    else:
        raise ValueError("missing ELF interpreter")
PY
    install -m 755 "$tmp/copilot" "$dest$private/copilot"
    cat >"$tmp/launcher" <<EOF
#!/bin/sh
export LD_LIBRARY_PATH="$runtime:$private/lib\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}"
exec "$private/copilot" "\$@"
EOF
    install -m 755 "$tmp/launcher" "$bin/copilot"
else
    install -m 755 "$tmp/copilot" "$bin/copilot"
fi
