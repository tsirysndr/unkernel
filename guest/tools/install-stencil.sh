#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Install target binaries without running them in the image builder.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?guest root required}
arch=${2:?guest architecture required}
platform=${3:?expected glibc, musl or nixos}
cache=${4:-"$vendor/downloads/stencil"}
case "$platform" in
    glibc|nixos) abi=linux ;;
    musl) abi=linux-musl ;;
    *) exit 2 ;;
esac
case "$arch" in
    aarch64) tern_arch=arm64; omp_arch=arm64; loader=ld-linux-aarch64.so.1 ;;
    x86_64) tern_arch=x86_64; omp_arch=x64; loader=ld-linux-x86-64.so.2 ;;
    *) exit 2 ;;
esac

case "$abi-$tern_arch" in
    linux-arm64)
        tern_sum=1f3ce1aace2c0ec0c513671579085906b4626f6e138b16bdd680c8c17c3c3429
        omp_sum=f10129bb10f23627e532d045ea83163c5e6d02ed6d9c2579377f43488cc2f1db
        ;;
    linux-x86_64)
        tern_sum=d5a06548d06d41552e134ea69ecfd438b9f84ac300ad52489dff998cdf71590f
        omp_sum=db61442cb892ff15771242432255121a56adc16f8204dbe0f4fd8dc042e36d14
        ;;
    linux-musl-arm64)
        tern_sum=05999c077fd416849520b664f7b362558e44736727af5f0a036cad9a45c44c3e
        omp_sum=5cdf7ada1f740daa840b324d1bc2d4b81719ce5d02df8fbacbd612af64620c25
        ;;
    linux-musl-x86_64)
        tern_sum=82cf360fb924058fc1a48aa490379968648ec1e91dffbc19fb61e7b2b438b190
        omp_sum=15b6c17bb84d03010cf2fc77a3cf2ad1ad95f3a7794a6286e6d589cd3f97ed87
        ;;
esac

tern=Tern-0.9.61-$abi-$tern_arch.tar.gz
omp=omp-$abi-$omp_arch
base=https://build.stencil.so/d
tern_release=https://github.com/tsirysndr/unkernel-assets/releases/download/image-tools-tern-0.9.61
fetch_verified "$tern_release/$tern" "$cache/$tern" "$tern_sum"
fetch_verified "$base/omp/20261220-034856-d2bc257/$omp" "$cache/19.8.6-$omp" "$omp_sum"

bin=$dest/usr/local/bin
bundle=/usr/local/libexec/stencil
mkdir -p "$bin" "$dest$bundle"
tar -xzf "$cache/$tern" -C "$dest$bundle" tern
install -m 755 "$cache/19.8.6-$omp" "$dest$bundle/omp"
for cmd in tern omp; do
    program=$bundle/$cmd
    if [[ $cmd == tern ]]; then program=$program/tern; fi
    if [[ $platform == nixos ]]; then
        runtime=${STENCIL_GLIBC_DIR:-/usr/local/libexec/unkernel-coding-agents/lib}
        test -f "$dest$runtime/$loader"
        rm -f "$bin/$cmd"
        cat >"$bin/$cmd" <<SH
#!/bin/sh
exec "$runtime/$loader" --argv0 "$program" --library-path "$runtime" "$program" "\$@"
SH
        chmod 755 "$bin/$cmd"
    else
        ln -sfn "$program" "$bin/$cmd"
    fi
done
install -m 755 "$(dirname "$0")/start-tern.sh" "$dest/usr/local/libexec/start-tern"
