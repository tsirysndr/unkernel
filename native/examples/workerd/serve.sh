#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
umask 077
os=${UNKERNEL_WORKERD_OS:-linux}
: "${UNKERNEL_API_TOKEN:?set a private worker token}"
case "$os" in xnu) memory=2048 ;; zircon) memory=1920 ;; *) memory=512 ;; esac
export UNKERNEL_WORKERD_MEMORY_MIB=${UNKERNEL_WORKERD_MEMORY_MIB:-$memory}
export UNKERNEL_WORKERD_SLOTS=${UNKERNEL_WORKERD_SLOTS:-2}
export UNKERNEL_WORKERD_CPUS=${UNKERNEL_WORKERD_CPUS:-1}
export UNKERNEL_WORKERD_MANAGED=0
if [ -n "${UNKERNEL_WORKERD_ENROLL_SSH:-}${UNKERNEL_WORKERD_ENROLL_SOCKET:-}" ]; then export UNKERNEL_WORKERD_MANAGED=1; fi
export UNKERNEL_WORKERD_NETWORK=${UNKERNEL_WORKERD_NETWORK:-1}
repo=$(cd "$(dirname "$0")/../../.." && pwd)
cluster_addr=${UNKERNEL_WORKERD_CLUSTER_ADDR:-}
if [ -n "$cluster_addr${WORKERD_CLUSTER_BUCKET:-}" ]; then
    : "${cluster_addr:?set UNKERNEL_WORKERD_CLUSTER_ADDR to a private cluster listener}"
    : "${WORKERD_CLUSTER_BUCKET:?set a dedicated cluster bucket and prefix}"
    : "${WORKERD_CLUSTER_KEY_FILE:-${WORKERD_CLUSTER_KEY:?set a shared cluster key or key file}}"
    set -- --cluster-addr="$cluster_addr" "$@"
fi
default_dir="$repo/vendor/build/workerd"
[ "$os" = linux ] || default_dir="$default_dir-$os"
[ -z "$cluster_addr" ] || default_dir="$default_dir-cluster"
runtime=${UNKERNEL_WORKERD_DIR:-"$default_dir"}
export UNKERNEL_WORKERD_VOLUMES=0
if [ -n "${UNKERNEL_WORKERD_VOLUME_PROVIDER:-}" ]; then
    [ -x "$UNKERNEL_WORKERD_VOLUME_PROVIDER" ] && [ -z "$cluster_addr" ] || { echo "Local disks require a local worker and executable provider" >&2; exit 1; }
    export UNKERNEL_WORKERD_VOLUMES=1
elif [ -e "$runtime/volumes/volumes.sqlite" ]; then
    echo "Configured volumes require UNKERNEL_WORKERD_VOLUME_PROVIDER" >&2; exit 1
fi
mkdir -p "$runtime/state" "$runtime/imports"
runtime=$(cd "$runtime" && pwd)
if [ -n "${UNKERNEL_WORKERD_BUNDLE:-}" ]; then
    cp "$UNKERNEL_WORKERD_BUNDLE" "$runtime/worker.js"
else
    bun build "$repo/js/workerd/worker.js" --target=browser --external=kernel.wasm --external=cloudflare:sockets --outfile="$runtime/worker.js"
fi
build="$repo/vendor/build"
flavor=""
[ "$UNKERNEL_WORKERD_CPUS" -le 1 ] || flavor=-mp
case "$os" in
    linux) kernel="$build/bundle/unkernel.wasm"; image_dir="$build/distro" ;;
    freebsd|openbsd|netbsd) kernel="$build/$os/$os${flavor}32.wasm"; image_dir="$build/$os" ;;
    xnu) kernel="$build/xnu/obj${flavor:+-smp}/RELEASE_ARM64_WASM/kernel.wasm"; image_dir="$build/xnu" ;;
    zircon) kernel="$build/zircon/zircon${flavor:+-smp}.wasm"; image_dir="$build/zircon" ;;
    *) echo "Unknown workerd OS: $os" >&2; exit 1 ;;
esac
bundle=${UNKERNEL_WORKERD_KERNEL:-"$kernel"}
if [ "$os" = linux ] && [ "$UNKERNEL_WORKERD_CPUS" -gt 1 ]; then
    bun "$repo/native/examples/workerd/runtime/smp-kernel.ts" "$bundle" "$runtime/smp.wasm"
    ln -sf smp.wasm "$runtime/kernel.wasm"
else
    ln -sf "$bundle" "$runtime/kernel.wasm"
fi
images=$(cd "${UNKERNEL_WORKERD_IMAGES:-$image_dir}" && pwd)
ln -sfn "$images" "$runtime/images"
bun "$repo/native/examples/workerd/runtime/host.js" images "$images" "$runtime/images.json" "$os"
ln -sf "$repo/native/crates/api/src/monitor.sh" "$runtime/monitor.sh"
ln -sf "$repo/native/crates/api/guest/herder-setup.sh" "$runtime/herder-setup.sh"
ln -sf "$repo/native/crates/api/guest/herder-control" "$runtime/herder-control"
set -- --experimental "$@"
cp "$repo/native/examples/workerd/worker.capnp" "$runtime/"
cd "$runtime"
capacity=$(mktemp -d /tmp/unkernel-capacity.XXXXXXXX)
bun "$repo/native/examples/workerd/runtime/host.js" resources "$capacity/api.sock" "$runtime/state" "$$" &
set -- --external-addr="capacity=unix:$capacity/api.sock" "$@"
if [ "$UNKERNEL_WORKERD_MANAGED" = 0 ]; then exec workerd serve worker.capnp "$@"; fi
if [ -n "${UNKERNEL_WORKERD_ENROLL_SOCKET:-}" ]; then
    exec workerd serve worker.capnp --external-addr="enroll=unix:$UNKERNEL_WORKERD_ENROLL_SOCKET" "$@"
fi
umask 077
ipc=$(mktemp -d /tmp/unkernel-enroll.XXXXXXXX)
export UNKERNEL_WORKERD_ENROLL_SOCKET="$ipc/enroll.sock"
bun "$repo/native/examples/workerd/runtime/host.js" enroll "$ipc/enroll.sock" "$runtime/state" "$$" &
helper=$!
trap 'kill "$helper" 2>/dev/null || :; wait "$helper" 2>/dev/null || :; rm -f "$ipc/enroll.sock"; rmdir "$ipc"' EXIT
workerd serve worker.capnp --external-addr="enroll=unix:$UNKERNEL_WORKERD_ENROLL_SOCKET" "$@" &
engine=$!
trap 'kill "$engine" 2>/dev/null || :' INT TERM
wait "$engine"
