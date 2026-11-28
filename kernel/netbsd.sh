#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
#
# Build the NetBSD kernel for wasm (.agents/netbsd.md): the NetBSD source
# tree (sparse) with kernel/patches/netbsd/ applied, NetBSD's host tools
# (nbmake, nbconfig), then the GENERIC kernel as a wasm64 module.
#
#   kernel/netbsd.sh src       clone NetBSD (sparse) into vendor/src/netbsd, apply the patches
#   kernel/netbsd.sh tools     build nbmake, nbconfig, nbgenassym, ... into vendor/build/netbsd-tools
#   kernel/netbsd.sh kernel    config + build sys/arch/wasm/compile/GENERIC/netbsd
#   kernel/netbsd.sh all       src, tools, kernel
#   kernel/netbsd.sh run [ARGS]  boot it on the SDK host (node js/cli.ts --kernel ...)
#   kernel/netbsd.sh export    re-export kernel/patches/netbsd from branch kw-wasm
#
# Needs clang and lld 22 from Homebrew (LLVM_BIN, WASM_LD override them) and
# Node 24 with JSPI (--experimental-wasm-jspi).

set -e
root=$(cd "$(dirname "$0")/.." && pwd)
src=$root/vendor/src/netbsd
tools=$root/vendor/build/netbsd-tools
obj=$root/vendor/build/netbsd-obj
compile=$src/sys/arch/wasm/compile/GENERIC
NETBSD_REPO=${NETBSD_REPO:-https://github.com/NetBSD/src}
NETBSD_COMMIT=${NETBSD_COMMIT:-02172b2d}	# trunk, 2026-11-28
LLVM_BIN=${LLVM_BIN:-/opt/homebrew/opt/llvm/bin}
WASM_LD=${WASM_LD:-/opt/homebrew/bin/wasm-ld}

# What the kernel and the host tools need from the tree.
sparse="sys tools usr.bin usr.sbin share/mk include common etc bin lib/libc lib/libutil
	external/bsd/byacc external/bsd/flex external/bsd/zstd external/public-domain/xz
	external/historical/nawk"

do_src() {
	if [ ! -d "$src/.git" ]; then
		mkdir -p "$root/vendor/src"
		git clone --filter=blob:none --no-checkout "$NETBSD_REPO" "$src"
		git -C "$src" sparse-checkout init --cone
		# shellcheck disable=SC2086
		git -C "$src" sparse-checkout set $sparse
		git -C "$src" checkout -q "$NETBSD_COMMIT"
	fi
	if ! git -C "$src" rev-parse -q --verify kw-wasm >/dev/null; then
		git -C "$src" checkout -q -b kw-wasm "$NETBSD_COMMIT"
		git -C "$src" am "$root"/kernel/patches/netbsd/*.patch
	fi
	git -C "$src" checkout -q kw-wasm
}

do_tools() {
	mkdir -p "$tools" "$obj"
	# TOOLS_BUILDRUMP: only the tools a kernel build needs (no compiler).
	(cd "$src" && ./build.sh -U -u -m evbarm -a aarch64 -T "$tools" -O "$obj" \
		-V TOOLS_BUILDRUMP=yes -V MKLLVM=no -V MKGCC=no -V MKMAN=no -V MKDOC=no \
		-V MKHTML=no -V MKCTF=no -N1 -j8 tools)
	# The make wrapper for MACHINE=wasm: config copies Makefile.wasm, so it
	# needs the machine name, not the toolchain (there is none in-tree).
	sed -e 's/^MACHINE=evbarm;/MACHINE=wasm;/' -e 's/^MAKEWRAPPERMACHINE=evbarm;/MAKEWRAPPERMACHINE=wasm;/' \
		-e 's#destdir.evbarm#destdir.wasm#' "$tools/bin/nbmake-evbarm" > "$tools/bin/nbmake-wasm"
	chmod +x "$tools/bin/nbmake-wasm"
}

do_kernel() {
	mkdir -p "$compile"
	cd "$compile"
	unset CPPFLAGS CFLAGS LDFLAGS
	"$tools/bin/nbconfig" -s ../../../.. -b . ../../conf/GENERIC
	"$tools/bin/nbmake-wasm" -j8 LLVM_BIN="$LLVM_BIN" WASM_LD="$WASM_LD"
	ls -l "$compile/netbsd"
}

do_run() {
	cd "$root"
	exec node --experimental-wasm-jspi --stack-trace-limit=40 js/cli.ts \
		--kernel "$compile/netbsd" --initrd none --distro none --no-net --no-jit --mem 128 "$@"
}

do_export() {
	rm -f "$root"/kernel/patches/netbsd/*.patch
	git -C "$src" format-patch -N -o "$root/kernel/patches/netbsd" "$NETBSD_COMMIT..kw-wasm"
}

case "${1:-all}" in
src) do_src ;;
tools) do_tools ;;
kernel) do_kernel ;;
all) do_src; do_tools; do_kernel ;;
run) shift; do_run "$@" ;;
export) do_export ;;
*) echo "usage: $0 src|tools|kernel|all|run [ARGS]|export" >&2; exit 2 ;;
esac
