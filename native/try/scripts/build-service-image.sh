#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run as root in a disposable Linux container with erofs-utils, curl, tar,
# gzip and proot. Cross-builds also need qemu-aarch64-static.
set -euo pipefail
base=$(realpath "${1:?Debian Try EROFS image required}")
out=$(realpath -m "${2:?output image path required}")
studios=$(realpath "${3:?prebuilt studios archive from build-studios.sh required}")
work=$(mktemp -d "$(dirname "$out")/.service-image.XXXXXX")
trap 'rm -rf "$work"' EXIT
root=$work/root
fsck.erofs --extract="$root" "$base"
test "$(cat "$root/usr/lib/kw-distro")" = debian
tar --no-same-owner -xzf "$studios" -C "$root"
# Only bind devices and name resolution into the disposable image.
guest=(proot -0 -r "$root" -b /dev -b /proc -b /etc/resolv.conf:/etc/resolv.conf! -w /)
if [[ $(uname -m) != aarch64 ]]; then guest+=(-q "$(command -v qemu-aarch64-static)"); fi
"${guest[@]}" /bin/sh -ec '
    export DEBIAN_FRONTEND=noninteractive PATH=/usr/sbin:/usr/bin:/sbin:/bin
    apt-get -o APT::Sandbox::User=root -o Acquire::ForceIPv4=true -o Acquire::Retries=3 -o Acquire::Languages=none update --error-on=any
    apt-get -o APT::Sandbox::User=root -o Acquire::ForceIPv4=true install -y --no-install-recommends pgcli mycli litecli
    apt-get clean
    pgcli --version && mycli --version && litecli --version
'
fetch() {
    curl -fsSL --retry 3 --retry-all-errors "$1" -o "$work/archive"
    echo "$2  $work/archive" | sha256sum -c -
}
fetch https://github.com/duckdb/duckdb/releases/download/v2.0.1/duckdb-cli-linux-arm64.tar.gz 84e37891fcc45c887e30220f51a4914995cd8174139e87f8efd311ac83c956a7
tar -xzf "$work/archive" -C "$work" duckdb
install -m 755 "$work/duckdb" "$root/usr/local/bin/duckdb-2.0.1"
ln -sfn duckdb-2.0.1 "$root/usr/local/bin/duckdb"
extensions=$root/usr/local/share/duckdb/extensions/v2.0.1/linux_arm64
install -d -m 755 "$extensions"
for ext in quack httpfs; do
    case "$ext" in
        quack) sha=0e5b0238552830046dbb8a8a2dcb57d2cbf22c05d21400b7affcb2faa266238c ;;
        httpfs) sha=8ec5abca653685519743ebb6bc480b693b14860c49bf1bca9603108ae837aadd ;;
    esac
    fetch "https://extensions.duckdb.org/v2.0.1/linux_arm64/$ext.duckdb_extension.gz" "$sha"
    gzip -dc "$work/archive" > "$extensions/$ext.duckdb_extension"
done
"${guest[@]}" /usr/local/bin/duckdb -csv -c "SET extension_directory='/usr/local/share/duckdb/extensions'; LOAD httpfs; LOAD quack; SELECT 42"
printf 'services-%s\n' "$(cat "$root/usr/lib/kw-image")" > "$root/usr/lib/kw-image"
mkfs.erofs -L kwroot -zzstd,8 -C131072 "$work/service.erofs" "$root"
fsck.erofs "$work/service.erofs"
mv "$work/service.erofs" "$out"
sha256sum "$out"
