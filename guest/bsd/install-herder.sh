#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
source "$(dirname "$0")/../../kernel/tools/env.sh"

stage=${1:?missing staging directory}
os=${2:?missing BSD name}
case "$os" in
    freebsd) digest=bf8ed705e7f95a780cd720e5dcf58b7f6f16907c98fcf50f8c532c1f34d2db9b ;;
    netbsd)  digest=aa8e845098c34ab8b97f32d7e2d72029a5149fa1605f00e07dc5e9af6748a50e ;;
    openbsd) digest=e22205e78d2fbcbd8b60519cd73b6c7f22757442f03544bce5016d0deccd44eb ;;
    *) echo "unsupported Herder target: $os" >&2; exit 1 ;;
esac
tag=v261209-94b187d
name=herder-$os-aarch64.tar.gz
archive=$vendor/downloads/herder/$tag/$name
fetch_verified "https://github.com/tsirysndr/unkernel-assets/releases/download/$tag/$name" "$archive" "$digest"

prefix="$stage/usr/local"
licenses="$prefix/share/licenses/herder"
mkdir -p "$prefix/bin" "$licenses"
tar -xzf "$archive" -C "$prefix" ./bin/herdr-core ./bin/herdr ./bin/herder
ln -sf herdr-core "$prefix/bin/hc"
tar -xzf "$archive" -C "$licenses" --strip-components 2 ./licenses
