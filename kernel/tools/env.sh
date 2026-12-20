# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Pooya Parsa <pooya@pi0.io>
# Sourced by setup.sh and the kernel/ and guest/ build scripts (bash). Sets:
#   root, vendor        repository root and its vendor/ directory
#   build               where the build outputs go: $KW_BUILD (an absolute
#                       path), default vendor/build; sources, downloads and
#                       the toolchain stay in vendor/
#   zig                 the zig binary ($ZIG, else zig on PATH)
# and provides abspath, ncpu, sha256_of, use_docker_host, real_bin,
# use_real_host_tools and fetch_verified. Everything here runs on Linux and
# macOS (BSD userland: no realpath -m, nproc or sha256sum -c).
#
# The guest's pins are next to their builders (guest/*/pins.sh,
# guest/tools/pins.sh), the kernel's and the toolchain's in kernel/build.sh.

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
vendor="$root/vendor"

# abspath PATH: PATH absolute and normalized, symlinks of the part that exists
# resolved; PATH need not exist (GNU realpath -m, which BSD realpath lacks).
abspath() {
	python3 -I -c 'import os, sys; print(os.path.realpath(sys.argv[1]))' "$1"
}

# ncpu: the online CPUs (nproc is GNU only).
ncpu() {
	getconf _NPROCESSORS_ONLN 2>/dev/null || nproc 2>/dev/null || echo 4
}

# sha256_of FILE: its SHA-256 as hex (sha256sum, else shasum).
sha256_of() {
	if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

# use_docker_host: whether the build runs in the Linux container
# (kernel/tools/docker-build.sh): on macOS, or with KW_DOCKER=1; KW_DOCKER=0
# never. The kernel tree has file names that differ only in case, and
# Kbuild wants GNU tools and elf.h, so a macOS host cannot build it natively.
use_docker_host() {
	[ -z "${KW_IN_DOCKER:-}" ] || return 1
	case "${KW_DOCKER:-}" in
	1) return 0 ;;
	0) return 1 ;;
	esac
	[ "$(uname -s)" = Darwin ]
}

build="$(abspath "${KW_BUILD:-$vendor/build}")"
zig="${ZIG:-$(command -v zig || true)}"

# real_bin NAME: the first NAME on PATH that is an ELF executable, else the
# first NAME on PATH at all (empty if none). Some hosts put wrapper scripts
# (for example auto-installing shims) ahead of the real tools; a wrapper that
# does not pass stdin through breaks steps that pipe into a tool
# (flex -> m4, `echo $HZ | bc` in the kernel build, `cc -x c -` probes).
real_bin() {
	local p magic
	while IFS= read -r p; do
		magic="$(head -c 4 "$p" 2>/dev/null | od -An -tx1 | tr -d ' \n')"
		if [ "$magic" = 7f454c46 ]; then
			echo "$p"
			return
		fi
	done < <(type -aP "$1")
	type -P "$1" || true
}

# use_real_host_tools: put symlinks to the real binaries of the host tools the
# builds run (see real_bin) first on PATH, in vendor/toolchain/host-bin. On a
# host without wrappers this changes nothing.
use_real_host_tools() {
	local dir="$vendor/toolchain/host-bin" t p
	mkdir -p "$dir"
	for t in m4 bc flex bison gcc g++ cc c++ clang clang++ ld.lld cmake ninja make perl python3; do
		p="$(real_bin "$t")"
		if [ -n "$p" ] && [ "$p" != "$dir/$t" ]; then
			ln -sfn "$p" "$dir/$t"
		fi
	done
	case ":$PATH:" in *":$dir:"*) ;; *) export PATH="$dir:$PATH" ;; esac
	export M4="${M4:-$dir/m4}"
}

# fetch_verified URL FILE SHA256: download URL to FILE unless FILE already
# exists with that checksum; fails if the download does not match.
fetch_verified() {
	local url="$1" file="$2" sum="$3"
	if [ -f "$file" ] && [ "$(sha256_of "$file")" = "$sum" ]; then
		return 0
	fi
	mkdir -p "$(dirname "$file")"
	echo "Downloading ${url%%\?*}" >&2
	curl -fL --retry 3 --retry-all-errors -o "$file.part" "$url"
	local got
	got="$(sha256_of "$file.part")"
	if [ "$got" != "$sum" ]; then
		echo "checksum mismatch for $url (expected $sum, got $got)" >&2
		rm -f "$file.part"
		return 1
	fi
	mv "$file.part" "$file"
}

need_zig() {
	if [ -z "$zig" ] || [ ! -x "$zig" ]; then
		echo "zig not found (need Zig 0.16; put it on PATH or set ZIG=/path/to/zig)" >&2
		exit 1
	fi
}
