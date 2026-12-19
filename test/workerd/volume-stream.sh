#!/bin/sh
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
# Requires release builds of unkernel-gateway and unkernel-remote-disk, Bun, Caddy and OpenSSL.
set -eu
umask 077
temp=$(mktemp -d)
trap 'rm -rf "$temp"' EXIT
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -subj /CN=localhost \
    -addext 'subjectAltName=DNS:localhost,IP:127.0.0.1' -keyout "$temp/key" -out "$temp/cert" 2>/dev/null
NODE_EXTRA_CA_CERTS="$temp/cert" bun "$(dirname "$0")/volume-stream.ts" "$temp"
