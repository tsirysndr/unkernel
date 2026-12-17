#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
root=$(realpath "${1:?pass the guest or profile root}")
[[ $root != / ]]
here=$(cd "$(dirname "$0")" && pwd)
dest="$root/opt/unkernel/cf"
mkdir -p "$dest" "$root/usr/local/bin"
cp "$here/cloudflare-cli/"{package.json,package-lock.json} "$dest/"
npm ci --prefix "$dest" --omit=dev --os=linux --cpu=arm64 --libc=glibc --ignore-scripts --no-fund --no-audit
cat >"$root/usr/local/bin/cf" <<'WRAPPER'
#!/bin/sh
export PATH="/opt/unkernel/cf/node_modules/node-linux-arm64/bin:$PATH"
exec node /opt/unkernel/cf/node_modules/cf/bin/cf "$@"
WRAPPER
chmod 755 "$root/usr/local/bin/cf"
