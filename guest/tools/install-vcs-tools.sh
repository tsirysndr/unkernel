#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Stage static binaries without executing guest code on the build host.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?image root required}
arch=${2:?Linux guest architecture required}
cache=${3:-"$vendor/downloads/vcs-tools"}
case "$arch" in
    aarch64)
        entire_arch=arm64
        entire_sum=4942283bcaa6886fec754696786362c1d67b2b376417bc5d9bc96bf76895d407
        tangled_sum=cc41618920019cbf07015a110df54b426aeac981bb7c5809ea0c70e8da15ffd5
        jj_sum=70e76772b37f5ef6bab8f896958b9bff9c9ace880b7219f7ca22a31887603dd9 ;;
    x86_64)
        entire_arch=amd64
        entire_sum=c34d70b69a1ac4b4dfbf8122582f4f788b5dd35dda5c2da8b521fb122804eb73
        tangled_sum=944590f226f60447f89186feb1c06287eb1460843dacec5753e415081a0edb73
        jj_sum=8b9f6a597d9c06a6e12cc4462438ce0b19c8bf493344423f8d66a099601ffd2e ;;
    *) echo "Unsupported Linux guest architecture: $arch" >&2; exit 2 ;;
esac

tangled=tangled-v0.1.0-$arch-linux
jj=jj-v0.48.0-$arch-unknown-linux-musl
fetch_verified "https://tangled.org/tangled.org/core/tags/cli-v0.1.0/download/$tangled.tar.gz" "$cache/$tangled.tar.gz" "$tangled_sum"
fetch_verified "https://github.com/jj-vcs/jj/releases/download/v0.48.0/$jj.tar.gz" "$cache/$jj.tar.gz" "$jj_sum"

entire_archive="$cache/entire-0.14.1-linux-$entire_arch.tar.gz"
fetch_verified "https://github.com/entireio/cli/releases/download/v0.14.1/entire_linux_$entire_arch.tar.gz" "$entire_archive" "$entire_sum"

bin="$dest/usr/local/bin"
mkdir -p "$bin"
stage=$(mktemp -d "$bin/.vcs-tools.XXXXXX")
trap 'rm -rf "$stage"' EXIT
tar -xzOf "$cache/$tangled.tar.gz" "$tangled/bin/tangled" > "$stage/tangled"
tar -xzOf "$cache/$jj.tar.gz" ./jj > "$stage/jj"
tar -xzf "$entire_archive" -C "$stage" entire git-remote-entire
for tool in tangled jj entire git-remote-entire; do
    chmod 755 "$stage/$tool"
    mv -f "$stage/$tool" "$bin/$tool"
done
