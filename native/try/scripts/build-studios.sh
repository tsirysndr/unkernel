#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Assemble ARM64 tools on the build host. Guest startup needs no package manager.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?output tar.gz required}
work=$(mktemp -d)
cid=
cleanup() { if [[ -n $cid ]]; then docker rm "$cid" >/dev/null; fi; rm -rf "$work"; }
trap cleanup EXIT
docker build --platform linux/arm64 -q --iidfile "$work/id" "$here/studios"
cid=$(docker create --platform linux/arm64 "$(cat "$work/id")" /unused)
mkdir -p "$work/opt"
docker cp "$cid:/opt/unkernel-studios" "$work/opt/"
cp "$here/studios/studio.config.cjs" "$here/../src/services/drizzle-preload.cjs" "$work/opt/unkernel-studios/"
COPYFILE_DISABLE=1 tar -czf "$work/studios.tar.gz" -C "$work" opt/unkernel-studios
mv "$work/studios.tar.gz" "$out"
