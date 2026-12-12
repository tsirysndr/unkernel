#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Tailscale for the sandbox network (Headscale): the Worker starts tailscaled
# and joins the container to the owner's tailnet (src/index.js).
set -eu
version=1.106.5
tmp=$(mktemp -d)
curl -fLsS --retry 3 -o "$tmp/ts.tgz" "https://pkgs.tailscale.com/stable/tailscale_${version}_amd64.tgz"
[ "$(sha256sum "$tmp/ts.tgz" | cut -d' ' -f1)" = 260dac5f494b7cac5f15afcf52231295e225d7d4200d3cee5af8ba53bc6ccf60 ] ||
    { echo "tailscale checksum mismatch" >&2; exit 1; }
tar -xzf "$tmp/ts.tgz" -C "$tmp"
install -m 755 "$tmp/tailscale_${version}_amd64/tailscale" "$tmp/tailscale_${version}_amd64/tailscaled" /usr/local/bin/
rm -rf "$tmp"
