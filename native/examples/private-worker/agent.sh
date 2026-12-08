#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
umask 077

install_agent() {
    case $(uname -s) in Linux) os=linux ;; Darwin) os=darwin ;; *) echo "Linux or macOS is required." >&2; exit 1 ;; esac
    case $(uname -m) in x86_64) arch=x86_64 ;; aarch64|arm64) arch=aarch64 ;; *) echo "A 64-bit ARM or Intel host is required." >&2; exit 1 ;; esac
    root="$HOME/.local/share/unkernel-worker-agent"
    mkdir -p "$root"
    tmp=$(mktemp -d "$root/.install.XXXXXXXX")
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM
    asset="unkernel-worker-agent-$os-$arch.tar.gz"
    url="https://github.com/tsirysndr/unkernel-assets/releases/latest/download/$asset"
    digest=$(curl -fsSL --retry 3 "$url.sha256" | awk 'NR == 1 {print $1}')
    case "$digest" in *[!0-9a-f]*|'') echo "Invalid agent checksum." >&2; exit 1 ;; esac
    [ "${#digest}" = 64 ] || exit 1
    if [ ! -x "$root/$digest/unkernel-worker-agent" ]; then
        curl -fsSL --retry 3 "$url" -o "$tmp/$asset"
        if command -v sha256sum >/dev/null 2>&1; then actual=$(sha256sum "$tmp/$asset")
        else actual=$(shasum -a 256 "$tmp/$asset"); fi
        [ "${actual%% *}" = "$digest" ] || { echo "Agent checksum mismatch." >&2; exit 1; }
        mkdir "$tmp/$digest"
        tar -xzf "$tmp/$asset" -C "$tmp/$digest"
        mv "$tmp/$digest" "$root/" || [ -x "$root/$digest/unkernel-worker-agent" ]
    fi
    rm -rf "$tmp"
    trap - EXIT HUP INT TERM
    exec "$root/$digest/unkernel-worker-agent" "$@"
}
install_agent "$@"
