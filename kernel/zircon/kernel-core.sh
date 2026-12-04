#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
src="$root/vendor/src/fuchsia-f25"
out="$root/vendor/build/zircon"
rev=$1
paths=(zircon/kernel zircon/system/public zircon/system/ulib
  zircon/third_party/lib zircon/third_party/ulib/cksum zircon/third_party/ulib/lz4 sdk/lib/iob zircon/vdso zircon/tools/zither
  sdk/lib/stdcompat sdk/lib/fit sdk/lib/fidl/cpp/wire/include sdk/lib/zbi-format
  build/testing/boot_tests src/lib/llvm-profdata src/performance/lib/fxt src/lib/zbitl src/lib/elfldltl src/zircon/lib
  src/lib/fxl/strings src/lib/fxl/third_party/icu tools/fidl/fidlc/src tools/fidl/fidlc/cmd
  tools/fidl/lib/fidlgen tools/fidl/lib/fidlgen_cpp tools/lib/color tools/lib/logger
  tools/lib/flagmisc tools/lib/isatty)
mkdir -p "$out" "$(dirname "$src")"
if [[ ! -d "$src/.git" ]]; then
  git init -q "$src"
  git -C "$src" remote add origin https://fuchsia.googlesource.com/fuchsia
  git -C "$src" config remote.origin.promisor true
  git -C "$src" config remote.origin.partialclonefilter blob:none
fi
if ! git -C "$src" rev-parse --verify -q HEAD >/dev/null; then
  git -C "$src" fetch --depth=1 --filter=blob:none origin "$rev"
  git -C "$src" sparse-checkout set "${paths[@]}"
  git -C "$src" checkout --detach "$rev"
fi
[[ $(git -C "$src" rev-parse HEAD) == "$rev" ]] || { echo "Unexpected Fuchsia revision in $src" >&2; exit 1; }
missing=()
for path in "${paths[@]}"; do
  [[ -d "$src/$path" ]] || missing+=("$path")
done
if (( ${#missing[@]} )); then git -C "$src" sparse-checkout add "${missing[@]}"; fi
patch="$root/kernel/patches/zircon/wasm64-kernel.patch"
previous="$out/applied-kernel.patch"
if ! git -C "$src" apply --reverse --check "$patch" 2>/dev/null; then
  if git -C "$src" apply --check "$patch" 2>/dev/null; then
    git -C "$src" apply "$patch"
  elif [[ -f "$previous" ]] && git -C "$src" apply --reverse --check "$previous"; then
    git -C "$src" apply --reverse "$previous"
    if ! git -C "$src" apply "$patch"; then
      git -C "$src" apply "$previous"
      exit 1
    fi
  else
    echo "Cannot apply the Zircon patch to the current sources at $src" >&2
    exit 1
  fi
fi
cp "$patch" "$previous"
if [[ ! -d "$out/syscalls" ]]; then
  python3 "$root/kernel/zircon/syscall-headers.py" "$src" "$out/syscalls"
fi
bash "$root/kernel/zircon/kernel-libraries.sh" "$src"
exec python3 "$root/kernel/zircon/kernel-core.py" "$src" "$out"
