#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
src=$1
checkout() {
  local path=$1 dir="$src/$1" rev url
  shift
  rev=$(git -C "$src" rev-parse "HEAD:$path")
  url=$(git config -f "$src/.gitmodules" --get "submodule.$path.url")
  if [[ ! -e "$dir/.git" ]]; then
    mkdir -p "$dir"
    git init -q "$dir"
    git -C "$dir" remote add origin "$url"
    git -C "$dir" config remote.origin.promisor true
    git -C "$dir" config remote.origin.partialclonefilter blob:none
  fi
  if ! git -C "$dir" rev-parse --verify -q HEAD >/dev/null; then
    git -C "$dir" fetch --depth=1 --filter=blob:none origin "$rev"
    git -C "$dir" sparse-checkout set "$@"
    git -C "$dir" checkout --detach "$rev"
  fi
  [[ $(git -C "$dir" rev-parse HEAD) == "$rev" ]] || { echo "Unexpected revision in $dir" >&2; exit 1; }
}
checkout third_party/lz4 lib
checkout third_party/boringssl/src include/openssl crypto/chacha crypto/fipsmodule/digest crypto/fipsmodule/sha crypto/fipsmodule/service_indicator
