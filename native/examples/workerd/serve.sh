#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
: "${UNKERNEL_API_TOKEN:?set a private worker token}"
export UNKERNEL_WORKERD_MEMORY_MIB=${UNKERNEL_WORKERD_MEMORY_MIB:-512}
export UNKERNEL_WORKERD_SLOTS=${UNKERNEL_WORKERD_SLOTS:-2}
export UNKERNEL_WORKERD_CPUS=${UNKERNEL_WORKERD_CPUS:-1}
export UNKERNEL_WORKERD_MANAGED=0
if [ -n "${UNKERNEL_WORKERD_ENROLL_SSH:-}${UNKERNEL_WORKERD_ENROLL_SOCKET:-}" ]; then export UNKERNEL_WORKERD_MANAGED=1; fi
export UNKERNEL_WORKERD_NETWORK=${UNKERNEL_WORKERD_NETWORK:-1}
repo=$(cd "$(dirname "$0")/../../.." && pwd)
runtime=${UNKERNEL_WORKERD_DIR:-"$repo/vendor/build/workerd"}
mkdir -p "$runtime/state"
bun build "$repo/js/workerd/worker.js" --target=browser --external=kernel.wasm --external=cloudflare:sockets --outfile="$runtime/worker.js"
bundle=${UNKERNEL_WORKERD_KERNEL:-"$repo/vendor/build/bundle/unkernel.wasm"}
if [ "$UNKERNEL_WORKERD_CPUS" -gt 1 ]; then
    bun "$repo/native/examples/workerd/runtime/smp-kernel.ts" "$bundle" "$runtime/smp.wasm"
    ln -sf smp.wasm "$runtime/kernel.wasm"
else
    ln -sf "$bundle" "$runtime/kernel.wasm"
fi
ln -sf "$repo/vendor/build/distro/alpine.erofs" "$runtime/alpine.erofs"
if [ "$UNKERNEL_WORKERD_CPUS" -gt 1 ]; then
    set -- --experimental "$@"
    sed '/name = "TOKEN"/a\
        (name = "CPU", unsafeEval = void),
' "$repo/native/examples/workerd/worker.capnp" > "$runtime/worker.capnp"
else
    cp "$repo/native/examples/workerd/worker.capnp" "$runtime/"
fi
cd "$runtime"
if [ "$UNKERNEL_WORKERD_MANAGED" = 0 ]; then exec workerd serve worker.capnp "$@"; fi
if [ -n "${UNKERNEL_WORKERD_ENROLL_SOCKET:-}" ]; then
    exec workerd serve worker.capnp --external-addr="enroll=unix:$UNKERNEL_WORKERD_ENROLL_SOCKET" "$@"
fi
umask 077
ipc=$(mktemp -d /tmp/unkernel-enroll.XXXXXXXX)
export UNKERNEL_WORKERD_ENROLL_SOCKET="$ipc/enroll.sock"
python3 "$repo/native/examples/workerd/enroll.py" &
helper=$!
trap 'kill "$helper" 2>/dev/null || :; wait "$helper" 2>/dev/null || :; rm -f "$ipc/enroll.sock"; rmdir "$ipc"' EXIT
workerd serve worker.capnp --external-addr="enroll=unix:$UNKERNEL_WORKERD_ENROLL_SOCKET" "$@" &
engine=$!
trap 'kill "$engine" 2>/dev/null || :' INT TERM
wait "$engine"
