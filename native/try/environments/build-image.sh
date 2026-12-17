#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Use a disposable Linux builder. The Debian build executes native ARM64 programs.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
base=$(realpath "${1:?pass the source Debian or NixOS EROFS}")
output=$(realpath -m "${2:?pass the destination EROFS}")
[[ $base != "$output" && ! -e $output ]]
work=$(mktemp -d "$(dirname "$output")/.dev-image.XXXXXX")
root=$work/root
trap 'rm -rf "$work"' EXIT
fsck.erofs --extract="$root" "$base"
os=$(cat "$root/usr/lib/kw-distro")
case "$os" in
    nixos) "$here/install-nix.sh" "$root" ;;
    debian)
        [[ $(uname -m) == aarch64 ]] || { echo "Use a Linux arm64 builder for the Debian environment." >&2; exit 1; }
        install -m 755 "$here/install-web.sh" "$root/tmp/build-starters"
        install -m 755 "$here/open-web.sh" "$root/usr/local/bin/sandbox-dev"
        mv "$root/etc/resolv.conf" "$work/resolv.conf"
        cp -L /etc/resolv.conf "$root/etc/resolv.conf"
        # chroot uses the container kernel and entropy. Do not pack device
        # files, build credentials, or the builder's DNS configuration.
        for device in null zero random urandom; do
            case $device in null) minor=3;; zero) minor=5;; random) minor=8;; urandom) minor=9;; esac
            rm -f "$root/dev/$device"
            mknod -m 666 "$root/dev/$device" c 1 "$minor"
        done
        chroot "$root" /bin/bash /tmp/build-starters
        "$here/install-workerd.sh" "$root"
        chroot "$root" /usr/bin/apt-get clean
        rm -f "$root/tmp/build-starters" "$root/dev/"{null,zero,random,urandom}
        mv "$work/resolv.conf" "$root/etc/resolv.conf" ;;
    *) echo "Unsupported base image: $os" >&2; exit 1 ;;
esac
printf '%s-dev-1\n' "$os" >"$root/usr/lib/kw-image"
mkfs.erofs --quiet -L kwroot -zzstd,3 -C131072 "$work/image.erofs" "$root"
fsck.erofs "$work/image.erofs"
mv "$work/image.erofs" "$output"
sha256sum "$output"
