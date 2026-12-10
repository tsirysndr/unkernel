#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Stage pinned static Linux binaries for the specified guest architecture.
set -eu

dest=${1:?image root required}
arch=${2:?guest architecture required}
fx_version=v0.0.20
crush_version=1.0.0
case "$arch" in
    aarch64)
        crush_arch=arm64
        fx_sum=cbe0e41a57e031d841f333a83ca18acc3dd0a33943ecbe91a428420a6adb72c8
        crush_sum=5fa575b79f7546bf6a953b3077effd2026c30825ade12c0dfc67150eeff9ab3e ;;
    x86_64)
        crush_arch=x86_64
        fx_sum=20bd61ac3d0558344d540f114d05088fc9f9f4cfeacfed394e785c9ac5af684a
        crush_sum=0f4b5c737e080a6d85dacc7b947523198732b543c89d98b686bf7a1d5dabb99e ;;
    *) echo "unsupported agent tool architecture: $arch" >&2; exit 2 ;;
esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cache=${3:-$tmp}
mkdir -p "$cache"
bin=$dest/usr/local/bin
doc=$dest/usr/local/share/doc
mkdir -p "$bin" "$doc/fx" "$doc/crush"

verified_archive() {
    archive=$cache/$1
    url=$2
    checksum=$3
    if [ ! -f "$archive" ] || ! verify "$archive" "$checksum"; then
        curl -fLsS --retry 3 --connect-timeout 15 --max-time 240 "$url" -o "$tmp/archive"
        verify "$tmp/archive" "$checksum"
        mv -f "$tmp/archive" "$archive"
    fi
}

verify() {
    if command -v sha256sum >/dev/null; then
        actual=$(sha256sum "$1")
    else
        actual=$(shasum -a 256 "$1")
    fi
    if [ "${actual%% *}" != "$2" ]; then
        echo "SHA-256 mismatch for $1" >&2
        return 1
    fi
}

fx_asset=fx-linux-$arch.tar.gz
verified_archive "$fx_version-$fx_asset" "https://github.com/vercel-labs/fx/releases/download/$fx_version/$fx_asset" "$fx_sum"
tar -xzOf "$archive" fx > "$tmp/fx"
tar -xzf "$archive" -C "$doc/fx" LICENSE THIRD_PARTY_NOTICES.md
install -m 755 "$tmp/fx" "$bin/fx"

crush_dir=crush_${crush_version}_Linux_$crush_arch
verified_archive "$crush_dir.tar.gz" "https://github.com/charmbracelet/crush/releases/download/v$crush_version/$crush_dir.tar.gz" "$crush_sum"
tar -xzOf "$archive" "$crush_dir/crush" > "$tmp/crush"
tar -xzOf "$archive" "$crush_dir/LICENSE.md" > "$doc/crush/LICENSE.md"
install -m 755 "$tmp/crush" "$bin/crush"
