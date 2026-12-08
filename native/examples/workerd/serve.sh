#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
: "${UNKERNEL_API_TOKEN:?set a private worker token}"
export UNKERNEL_WORKERD_MEMORY_MIB=${UNKERNEL_WORKERD_MEMORY_MIB:-512}
export UNKERNEL_WORKERD_SLOTS=${UNKERNEL_WORKERD_SLOTS:-2}
repo=$(cd "$(dirname "$0")/../../.." && pwd)
runtime=${UNKERNEL_WORKERD_DIR:-"$repo/vendor/build/workerd"}
mkdir -p "$runtime/state"
bun build "$repo/js/workerd/worker.js" --target=browser --external=kernel.wasm --outfile="$runtime/worker.js"
ln -sf "$repo/vendor/build/bundle/unkernel.wasm" "$runtime/kernel.wasm"
ln -sf "$repo/vendor/build/distro/alpine.erofs" "$runtime/alpine.erofs"
cp "$repo/native/examples/workerd/worker.capnp" "$runtime/"
cd "$runtime"
exec workerd serve worker.capnp "$@"
