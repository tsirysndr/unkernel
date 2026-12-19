#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run from the repository root with a release binary, platform and output directory.
set -eu
binary=$1 platform=$2 out=$3
mkdir -p "$out"
out=$(cd "$out" && pwd)
pkg=$(mktemp -d)
trap 'rm -rf "$pkg"' EXIT
install -m 755 "$binary" "$pkg/unkernel-worker-agent"
install -m 755 "$(dirname "$binary")/unkernel-remote-disk" "$pkg/unkernel-remote-disk"
sdk=$pkg/sdk
for file in native/examples/private-worker/storage.js native/examples/workerd/serve.sh native/examples/workerd/worker.capnp native/examples/workerd/runtime/host.js native/examples/workerd/runtime/volumes.js native/examples/workerd/runtime/volume-peer.js native/examples/workerd/runtime/volume-control.js native/examples/workerd/runtime/provider-control.js native/examples/workerd/runtime/volume-stream.js native/crates/api/src/monitor.sh native/crates/api/guest/herder-setup.sh native/crates/api/guest/herder-control; do
    mkdir -p "$sdk/$(dirname "$file")"
    cp "$file" "$sdk/$file"
done
bun build native/examples/workerd/runtime/smp-kernel.ts --target=bun --outfile="$sdk/native/examples/workerd/runtime/smp-kernel.ts"
bun build js/workerd/worker.js --target=browser --external=kernel.wasm --external=cloudflare:sockets --outfile="$sdk/worker.js"
name="unkernel-worker-agent-$platform.tar.gz"
tar -C "$pkg" -czf "$out/$name" unkernel-worker-agent unkernel-remote-disk sdk
(cd "$out" && shasum -a 256 "$name" > "$name.sha256")
