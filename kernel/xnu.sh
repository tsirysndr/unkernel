#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
#
# Build XNU (Darwin, macOS 15.6's kernel) for wasm (.agents/xnu.md): the
# XNU tree with kernel/patches/xnu/ applied (machine config ARM64^WASM,
# osfmk/wasm), the open-source kexts it needs built in (libpthread, HFS),
# and a root disk of this Mac's own macOS user space. Runs on macOS: the
# user space is the host's (not redistributable), and so are hdiutil and
# Apple's clang for MIG.
#
#   kernel/xnu.sh src       clone XNU, libpthread, HFS and AvailabilityVersions into
#                           vendor/src, apply the patches (branch kw-wasm)
#   kernel/xnu.sh kernel    zig build (kwemu), the Kernel.framework headers, the kexts
#                           (vendor/build/xnu/libkwkexts.a), the kernel; lowered to
#                           vendor/build/xnu/xnu32.wasm
#   kernel/xnu.sh image     vendor/build/xnu/root.img: HFS+ root of this Mac's macOS
#                           (kernel/tools/xnu-rootfs.sh)
#   kernel/xnu.sh all       src, kernel, image
#   kernel/xnu.sh boot [ARGS]  boot multi-user from root.img (--disk) to a console login
#   MEM=MiB kernel/xnu.sh boot  memory (default 2048)
#   kernel/xnu.sh export    re-export kernel/patches/xnu from branch kw-wasm
#
# Needs clang and lld 22 from Homebrew (LLVM_BIN, WASM_LD override them),
# Xcode's clang (MIG), Zig 0.16, Binaryen, Node 24 with JSPI.

set -e
root=$(cd "$(dirname "$0")/.." && pwd)
vsrc=$root/vendor/src
src=$vsrc/xnu
out=$root/vendor/build/xnu
MEM=${MEM:-2048}
XNU_TAG=${XNU_TAG:-xnu-11417.140.69}			# macOS 15.6
XNU_BASE=43a90889846e00bfb5cf1d255cdc0a701a1e05a4	# $XNU_TAG
PTHREAD_TAG=${PTHREAD_TAG:-libpthread-536}
HFS_TAG=${HFS_TAG:-hfs-683.120.3}
AV_TAG=${AV_TAG:-AvailabilityVersions-157.2}
OSS=https://github.com/apple-oss-distributions
LLVM_BIN=${LLVM_BIN:-/opt/homebrew/opt/llvm/bin}
WASM_LD=${WASM_LD:-/opt/homebrew/bin/wasm-ld}
WASM_OPT=${WASM_OPT:-wasm-opt}
tools=$root/kernel/tools

clone() {	# repo tag dir
	[ -d "$3/.git" ] || git -c advice.detachedHead=false clone -q --depth 1 -b "$2" "$OSS/$1.git" "$3"
}

do_src() {
	mkdir -p "$vsrc"
	clone xnu "$XNU_TAG" "$src"
	clone libpthread "$PTHREAD_TAG" "$vsrc/libpthread"
	clone hfs "$HFS_TAG" "$vsrc/hfs"
	clone AvailabilityVersions "$AV_TAG" "$vsrc/AvailabilityVersions"
	if ! git -C "$src" rev-parse -q --verify kw-wasm >/dev/null; then
		git -C "$src" checkout -q -b kw-wasm "$XNU_BASE"
		git -C "$src" am "$root"/kernel/patches/xnu/*.patch
	fi
	git -C "$src" checkout -q kw-wasm
}

# AvailabilityVersions' newest tag stops at macOS 14.3 and iOS 17.3: XNU
# 11417 needs the versions up to 15.6 and 18.6.
availability() {
	a=$out/sdk/availability.pl
	mkdir -p "$out/sdk"
	cat > "$a" <<EOF
#!/bin/sh
out=\$("$vsrc/AvailabilityVersions/availability" "\$@")
case "\$1" in
--macosx) echo "\$out 14.4 14.5 14.6 15.0 15.1 15.2 15.3 15.4 15.5 15.6" ;;
--ios) echo "\$out 17.4 17.5 17.6 18.0 18.1 18.2 18.3 18.4 18.5 18.6" ;;
*) echo "\$out" ;;
esac
EOF
	chmod +x "$a"
	echo "$a"
}

xnu_make() {
	(cd "$src" && env RC_DARWIN_KERNEL_VERSION=24.6.0 AVAILABILITY_PL="$(availability)" \
		make SDKROOT=macosx ARCH_CONFIGS=ARM64 KERNEL_CONFIGS=RELEASE MACHINE_CONFIGS=WASM \
		OBJROOT="$out/obj" SYMROOT="$out/sym" DSTROOT="$out/dst" \
		CC="$LLVM_BIN/clang" CXX="$LLVM_BIN/clang++" MIGCC="$(xcrun -find clang)" \
		WASM_LD="$WASM_LD" KWEMU="$root/zig-out/lib/libkwemu.a" KWKEXTS="$out/libkwkexts.a" \
		BUILD_WERROR=0 -j"$(sysctl -n hw.ncpu)" "$@")
}

# The kexts XNU's kernelcache would hold, built against the installed
# Kernel.framework headers as kexts are, into one library the kernel
# links; bsd/dev/wasm/kw_kexts.c starts them.
do_kexts() {
	kf=$out/dst/System/Library/Frameworks/Kernel.framework/Versions/A
	o=$out/kexts
	rm -rf "$o"
	mkdir -p "$o"
	cc="$LLVM_BIN/clang --target=wasm64-unknown-unknown -O2 -g -nostdlibinc -ffreestanding \
	 -fno-builtin -fno-common -fblocks -fno-stack-protector -ffunction-sections -fdata-sections \
	 -mbulk-memory -mnontrapping-fptoint -msign-ext -mmutable-globals \
	 -include $src/osfmk/wasm/kw_wasm_prefix.h \
	 -D__arm64__=1 -D__arm64=1 -D__AARCH64EL__=1 -D__ARM_64BIT_STATE=1 -D__APPLE__=1 -D__MACH__=1 \
	 -D__MACHO__=1 -DLP64 -DPAGE_SIZE_FIXED -D__ENVIRONMENT_MAC_OS_X_VERSION_MIN_REQUIRED__=150600 \
	 -D__ENVIRONMENT_OS_VERSION_MIN_REQUIRED__=150600 -DKERNEL -DKERNEL_PRIVATE -DPRIVATE -DAPPLE \
	 -I$kf/PrivateHeaders -I$kf/Headers -I$src/EXTERNAL_HEADERS -I$tools/xnu-kext -w \
	 -Werror=implicit-function-declaration -Werror=incompatible-function-pointer-types \
	 -Werror=return-type -Wno-error=int-conversion"
	objs=
	# libpthread's kern/ (pthread.kext), as its kext.xcconfig builds it.
	p=$vsrc/libpthread
	for f in kern_init kern_support kern_synch; do
		# shellcheck disable=SC2086
		$cc -I$p -I$p/private -I$p/include -DXNU_KERNEL_PRIVATE -DMACH_KERNEL_PRIVATE \
			-DABSOLUTETIME_SCALAR_TYPE -DNEEDS_SCHED_CALL_T -D__PTHREAD_EXPOSE_INTERNALS__ \
			-Dpthread_kern=kw_pthread_kern -Dcurrent_uthread=kw_pthread_current_uthread \
			-Dport_name_to_thread=kw_kext_port_name_to_thread \
			-c "$p/kern/$f.c" -o "$o/pthread_$f.o"
		objs="$objs $o/pthread_$f.o"
	done
	# HFS.kext and HFSEncodings.kext (hfs core/ and hfs_encodings/).
	h=$vsrc/hfs
	hf="-I$h/core -I$h/hfs_encodings -include $h/core/kext-config.h -DXNU_KERNEL_PRIVATE=0"
	for f in "$h"/core/*.c "$h"/hfs_encodings/hfs_encodings.c \
	    "$h"/hfs_encodings/hfs_encodinghint.c "$tools/xnu-kext/kw_hfs.c"; do
		b=$(basename "$f" .c)
		ef=
		case $f in */hfs_encodings/*) ef=-Dhfs_allocated=hfs_encodings_allocated ;; esac
		# shellcheck disable=SC2086
		$cc $hf $ef -c "$f" -o "$o/hfs_$b.o"
		objs="$objs $o/hfs_$b.o"
	done
	# shellcheck disable=SC2086
	$cc $hf -x c++ -std=gnu++17 -fno-exceptions -fno-rtti -fno-c++-static-destructors \
		-c "$h/core/hfs_iokit.cpp" -o "$o/hfs_hfs_iokit.o"
	objs="$objs $o/hfs_hfs_iokit.o"
	# shellcheck disable=SC2086
	python3 -I "$tools/xnu-kpi-thunks.py" "$src/config" "$o/kpi-thunks.s" $objs
	"$LLVM_BIN/clang" --target=wasm64-unknown-unknown -c "$o/kpi-thunks.s" -o "$o/kpi-thunks.o"
	rm -f "$out/libkwkexts.a"
	# shellcheck disable=SC2086
	"$LLVM_BIN/llvm-ar" rcs "$out/libkwkexts.a" $objs "$o/kpi-thunks.o"
}

do_kernel() {
	(cd "$root" && zig build -Dkwemu-jit=true)
	cp "$root/include/kw_emu.h" "$src/osfmk/wasm/kw_emu.h"
	mkdir -p "$out"
	xnu_make installhdrs > "$out/installhdrs.log" 2>&1 || { tail -20 "$out/installhdrs.log"; exit 1; }
	do_kexts
	rm -f "$out/obj/RELEASE_ARM64_WASM/kernel.wasm"
	xnu_make > "$out/build.log" 2>&1 || { grep -m20 "error:" "$out/build.log"; exit 1; }
	"$WASM_OPT" -g --memory64-lowering --table64-lowering -O2 --enable-bulk-memory \
		--enable-sign-ext --enable-nontrapping-float-to-int --enable-mutable-globals \
		--enable-exception-handling --enable-gc --enable-reference-types \
		"$out/obj/RELEASE_ARM64_WASM/kernel.wasm" -o "$out/xnu32.wasm"
	ls -l "$out/obj/RELEASE_ARM64_WASM/kernel.wasm" "$out/xnu32.wasm"
}

do_image() {
	"$tools/xnu-rootfs.sh" "$out/root.img" "${SIZE:-10g}"
}

# Multi-user from root.img: launchd, then getty and login on the console.
do_boot() {
	cd "$root"
	exec node --experimental-wasm-jspi --stack-trace-limit=40 js/cli.ts \
		--kernel "$out/xnu32.wasm" --initrd none --disk "$out/root.img" \
		--distro none --no-net --mem "$MEM" "$@"
}

do_export() {
	rm -f "$root"/kernel/patches/xnu/*.patch
	mkdir -p "$root/kernel/patches/xnu"
	git -C "$src" format-patch -N -o "$root/kernel/patches/xnu" "$XNU_BASE..kw-wasm"
}

case "${1:-all}" in
src) do_src ;;
kernel) do_kernel ;;
image) do_image ;;
all) do_src; do_kernel; do_image ;;
boot) shift; do_boot "$@" ;;
export) do_export ;;
*) echo "usage: $0 src|kernel|image|all|boot [ARGS]|export" >&2; exit 2 ;;
esac
