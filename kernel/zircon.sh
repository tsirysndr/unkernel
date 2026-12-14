#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Build Zircon on wasm64 from a sparse, pinned Fuchsia source tree.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
rev=f05013a0637600fff5c29ad1d5402e563925e54a
cache="$root/vendor/src/zircon-f25"
out="$root/vendor/build/zircon"
case "${1:-}" in
  kernel|kernel-core|kernel-smp)
    flavor=core
    emu_flags=(-Dkwemu-jit=true)
    module=zircon
    link_flags=(--export-table)
    if [[ $1 == kernel-smp ]]; then
      export KW_ZIRCON_SMP=1
      flavor=smp
      module=zircon-smp
      emu_flags+=(-Dkwemu-atomics=true)
      link_flags+=(--shared-memory --max-memory=4294967296 --export=__wasm_init_memory_flag --export=kw_secondary_entry)
    else
      export KW_ZIRCON_SMP=0
    fi
    bash "$root/kernel/zircon/kernel-core.sh" "$rev"
    if [[ $1 == kernel-core ]]; then exit 0; fi
    emulator="$out/kwemu-$flavor/lib/libkwemu.a"
    (cd "$root" && zig build zircon-kwemu "${emu_flags[@]}" --prefix "$out/kwemu-$flavor")
    ld=${WASM_LD:-wasm-ld}
    if [[ $(uname -s) == Darwin ]]; then ld=${WASM_LD:-$(brew --prefix lld@22)/bin/wasm-ld}; fi
    build=$(mktemp -d "$out/link.XXXXXX")
    trap 'rm -rf "$build"' EXIT
    "$ld" -mwasm64 --import-memory --global-base=65536 --export=_start \
      --export=wasm_host_irqs --export=ret_from_fork --export=__heap_base \
      "${link_flags[@]}" --whole-archive "$out/libzircon-$flavor.a" --no-whole-archive "$emulator" \
      -o "$build/$module.wasm"
    mv "$build/$module.wasm" "$out/"
    exit 0 ;;

  starnix-patch)
    src=${2:-"$root/vendor/src/fuchsia-f25"}
    patchfile="$root/kernel/patches/zircon/starnix-vsock.patch"
    if [[ $(git -C "$src" rev-parse HEAD) != "$rev" ]]; then
      echo "Starnix requires Fuchsia revision $rev" >&2
      exit 1
    fi
    while IFS=$'\t' read -r added removed path; do
      if [[ ! -e "$src/$path" && $(git -C "$src" ls-files -t -- "$path") == "S $path" ]]; then
        git -C "$src" restore --worktree --ignore-skip-worktree-bits -- "$path"
      fi
    done < <(git apply --numstat "$patchfile")
    if ! git -C "$src" apply --reverse --check "$patchfile" 2>/dev/null; then
      git -C "$src" apply "$patchfile"
    fi
    exit 0 ;;
  debian-zbi)
    exec bash "$root/kernel/zircon/debian/build.sh" "$out" ;;
  debian)
    cpus=${2:-1}
    case "$cpus" in
      1) module=zircon; target=kernel ;;
      2|3|4) module=zircon-smp; target=kernel-smp ;;
      *) echo "usage: $0 debian [1-4]" >&2; exit 2 ;;
    esac
    if [[ ! -f "$out/$module.wasm" || "$root/kernel/patches/zircon/wasm64-kernel.patch" -nt "$out/$module.wasm" ]]; then
      "$0" "$target"
    fi
    for input in "$root/guest/tools/neovim/"* "$root/native/crates/api/src/monitor.sh" "$root/guest/tools/"{install-console-tools.sh,linux-console-tools.py,git-tools-apks,install-dev-tools.sh} "$root/guest/tools/install-eza.sh" "$root/guest/tools/install-blesh.sh" "$root/guest/tools/install-rex.sh" "$root/guest/src/rex-linux.c" "$root/kernel/zircon/debian/"{build.sh,btop-proc-stat.patch,console.c,fidl.h,network.c,vsock.c,ifconfig,console-login.pl,debian.cm,image.py,install-packages.ts,packages,sdk-link.py}; do
      if [[ ! -f "$out/debian.zbi" || "$input" -nt "$out/debian.zbi" ]]; then
        "$0" debian-zbi
        break
      fi
    done
    echo "Operator login password file: $out/login-passwords" >&2
    exec node --experimental-wasm-jspi "$root/js/cli.ts" --kernel "$out/$module.wasm" --cpus "$cpus" \
      --initrd "$out/debian.zbi" --mem 1920 --distro none ;;
  starnix-zbi)
    mkdir -p "$out"
    exec python3 "$root/kernel/zircon/workbench-image.py" "$out" ;;
  terminal-zbi)
    mkdir -p "$out"
    exec python3 "$root/kernel/zircon/userboot-files.py" --terminal "$out/terminal.zbi" ;;
  early-console|restricted-check|elf-check|userboot-entry) ;;
  *) echo "usage: $0 kernel|kernel-smp|kernel-core|terminal-zbi|starnix-zbi|starnix-patch|debian-zbi|debian|early-console|restricted-check|elf-check|userboot-entry" >&2; exit 2 ;;
esac
mkdir -p "$cache/lk" "$out"
build=$(mktemp -d "$out/build.XXXXXX")
trap 'rm -rf "$build"' EXIT
mkdir -p "$build/lk"
source_file() {
  local upstream=$1 dest=$2 digest=$3
  mkdir -p "$(dirname "$cache/$dest")" "$(dirname "$build/$dest")"
  if ! echo "$digest  $cache/$dest" | shasum -a 256 -c - >/dev/null 2>&1; then
    curl -fsSL --retry 3 --max-time 60 "https://fuchsia.googlesource.com/fuchsia/+/$rev/$upstream?format=TEXT" |
      base64 -d > "$build/download"
    echo "$digest  $build/download" | shasum -a 256 -c - >/dev/null
    mv "$build/download" "$cache/$dest"
  fi
  cp "$cache/$dest" "$build/$dest"
}
source_file zircon/kernel/top/init.cc init.cc 2a8ee7fc01add2a16e0c605df99ebc3cfeca0c9f387466e9dc19bcc07e791c16
source_file zircon/kernel/lib/init/include/lk/init.h lk/init.h f8df0bdc1a86d71bd7fe0cd576ea0d9f5b78842fb9af5cffa2c21a908905e324
patch -d "$build" -p1 < "$root/kernel/patches/zircon/wasm-init.patch"
cxx=${CXX:-clang++}
ld=${WASM_LD:-wasm-ld}
if [[ $(uname -s) == Darwin ]]; then
  cxx=${CXX:-$(brew --prefix llvm@22)/bin/clang++}
  ld=${WASM_LD:-$(brew --prefix lld@22)/bin/wasm-ld}
fi
flags=(--target=wasm64-unknown-unknown -ffreestanding -fno-exceptions -fno-rtti -std=c++20 -Os -I"$build")
"$cxx" "${flags[@]}" -c "$build/init.cc" -o "$build/init.o"
objects=("$build/init.o" "$build/platform.o")
if [[ $1 != early-console ]]; then
  if [[ ! -f "$root/zig-out/lib/libkwemu.a" ]]; then
    (cd "$root" && zig build)
  fi
  flags+=(-I"$root/include" -mbulk-memory)
  check_source=$1
  if [[ $1 == elf-check ]]; then
    flags+=(-DKW_ELF_CHECK)
    format=sdk/lib/zbi-format/include/lib/zbi-format
    source_file "$format/zbi.h" lib/zbi-format/zbi.h 687ff4183b2712b6feb0a0754fc84e372c5ab2afcd20ed6aa4fcc062ec0d29a2
    source_file "$format/internal/bootfs.h" lib/zbi-format/internal/bootfs.h e4788d80bede9e45fe43f18b9f104ae38b8c10886ac723cdffdd11ab2e632d9b
    source_file "$format/internal/storage.h" lib/zbi-format/internal/storage.h 2c8808a7949c5e1bb22e3e4478ab63259c1eee99aebe5a91be49298c44dcae4a
    "$cxx" "${flags[@]}" -c "$root/kernel/zircon/boot-image.cc" -o "$build/boot-image.o"
    objects+=("$build/boot-image.o")
    prefix=zircon/kernel/lib/userabi
    source_file "$prefix/vdso/zircon-syscall-arm64.S" zircon-syscall-arm64.S 26af7a62cc130d0a2911e055d5044a0970c5419d7210ca49e3d260a259860d3c
    source_file "$prefix/include/lib/userabi/vdso-arm64.h" lib/userabi/vdso-arm64.h 91d168e3c3d04207bc9d9c9c29a69c216140bab5ec115892edce6568cc0d4433
    "$cxx" --target=aarch64-unknown-fuchsia -I"$build" -c "$root/kernel/zircon/elf-probe.S" -o "$build/probe.o"
    elf_ld=${ELF_LD:-$(dirname "$(command -v "$ld")")/ld.lld}
    "$elf_ld" -m aarch64elf --image-base=0x10000 -z max-page-size=4096 \
      -e _start "$build/probe.o" -o "$build/elf-probe"
    python3 "$root/kernel/zircon/probe-zbi.py" "$build/elf-probe" "$build/elf-probe.zbi"
    source_file "$prefix/vdso/zx_status_get_string.cc" zx_status_get_string.cc ace3acf63b98da9bc1e9c8ce7184648374b6a02a55bbd2931837760aaca62410
    source_file zircon/system/public/zircon/errors.h zircon/errors.h 27ef51898bdf337ed6c95779600010fc1c1f734cca54f288c8b8fc208a5e7beb
    patch -d "$build" -p1 < "$root/kernel/patches/zircon/bootstrap-vdso.patch"
    armcc=("$cxx" --target=aarch64-unknown-fuchsia -I"$build")
    rodso=("$elf_ld" -m aarch64elf -shared -Bsymbolic --no-undefined -z max-page-size=4096 -T "$root/kernel/zircon/rodso.ld")
    "${armcc[@]}" -c "$root/kernel/zircon/probe-vdso.S" -o "$build/vdso.o"
    "${armcc[@]}" -ffreestanding -fPIC -Os -c "$build/zx_status_get_string.cc" -o "$build/status.o"
    "${rodso[@]}" -e probe_call "$build/vdso.o" "$build/status.o" -o "$build/probe-vdso"
    nm=${LLVM_NM:-$(dirname "$(command -v "$cxx")")/llvm-nm}
    "$nm" --defined-only "$build/probe-vdso" > "$build/vdso.sym"
    symbol() {
      awk -v name="$1" '$3 == name { print "0x" $1; found=1 } END { if (!found) exit 1 }' "$build/vdso.sym"
    }
    probe_offset=$(symbol probe_call)
    status_offset=$(symbol zx_status_get_string)
    sysret_offset=$(symbol CODE_SYSRET_probe_VIA_probe)
    flags+=(--embed-dir="$build" -Wno-c23-extensions "-DPROBE_SYSRET_OFFSET=$sysret_offset")
    "${armcc[@]}" -c "$root/kernel/zircon/process-probe.S" -o "$build/process.o"
    "${rodso[@]}" --defsym="probe_call=ALIGN(_end,4096)+$probe_offset" \
      --defsym="zx_status_get_string=ALIGN(_end,4096)+$status_offset" -e _start "$build/process.o" -o "$build/process-probe"
    python3 "$root/kernel/zircon/probe-zbi.py" "$build/process-probe" "$build/process-probe.zbi"
  elif [[ $1 == userboot-entry ]]; then
    python3 "$root/kernel/zircon/userboot-files.py" "$cache" "$build"
    flags+=(-DKW_USERBOOT_ENTRY --embed-dir="$build" -Wno-c23-extensions)
    check_source=elf-check
  else
    flags+=(-DKW_RESTRICTED_CHECK)
  fi
  "$cxx" "${flags[@]}" -c "$root/kernel/zircon/$check_source.cc" -o "$build/check.o"
  objects+=("$build/check.o" "$root/zig-out/lib/libkwemu.a")
fi
"$cxx" "${flags[@]}" -c "$root/kernel/zircon/early-console.cc" -o "$build/platform.o"
"$ld" -mwasm64 --no-entry --import-memory --export=_start --export=wasm_host_irqs \
  --export=ret_from_fork --export=__heap_base "${objects[@]}" -o "$build/$1.wasm"
if [[ $1 == elf-check ]]; then mv "$build/process-probe.zbi" "$build/elf-probe" "$build/elf-probe.zbi" "$out/"; fi
mv "$build/$1.wasm" "$out/"
