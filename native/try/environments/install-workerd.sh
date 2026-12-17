#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
root=$(realpath "${1:?pass the guest image root}")
[[ $root != / ]]
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
version=1.20261216.1
curl -fsSL --retry 3 "https://registry.npmjs.org/@cloudflare/workerd-linux-arm64/-/workerd-linux-arm64-$version.tgz" -o "$work/workerd.tgz"
echo "65a62b657cdd21284a288a5ab14f7a54666024b1f18618de1814133a5f120c47  $work/workerd.tgz" | sha256sum -c -
tar -xzf "$work/workerd.tgz" -C "$work" package/bin/workerd
install -D -m 755 "$work/package/bin/workerd" "$root/usr/local/bin/workerd"
install -d -o 1000 -g 1000 "$root/home/user/projects/workerd"
install -o 1000 -g 1000 -m 644 "$here/workerd/"* "$root/home/user/projects/workerd/"
