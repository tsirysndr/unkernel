#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Let Ubuntu apt install its own ARM64 packages and maintain its dpkg database.
set -euo pipefail
. "$(dirname "$0")/../lib/env.sh"
stage=${1:?Ubuntu root required}
[[ -f $base_bundle ]] || { echo "Ubuntu Homebrew needs $base_bundle (build the base bundle first)" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
erofs=$("$guest/tools/erofs-utils.sh")
"$erofs/mkfs.erofs" --quiet -L kwroot -zlz4 "$work/ubuntu.erofs" "$stage"
node "$guest/tools/vm-run.ts" "$base_bundle" "$work/ubuntu.erofs" --net --mem 768 --timeout 600     --get "/tmp/ubuntu-brew-deps.tar=$work/deps.tar" '
        set -eu
        export DEBIAN_FRONTEND=noninteractive
        apt-get -qq -o Acquire::Languages=none -o Acquire::Retries=2 update
        apt-get -qq install -y --no-install-recommends curl file ca-certificates
        upper=/run/kw-lower/kw/tmp/upper
        test -f "$upper/var/lib/dpkg/status"
        tar -C "$upper" --exclude=./var/cache --exclude=./var/log --exclude=./var/lib/apt/lists             --exclude=./var/lib/dpkg/lock --exclude=./var/lib/dpkg/lock-frontend             --exclude=./etc/machine-id --exclude=./etc/resolv.conf             -cf /tmp/ubuntu-brew-deps.tar .
    '
tar -xpf "$work/deps.tar" --no-same-owner -C "$stage"
