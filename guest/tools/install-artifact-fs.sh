#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Cross-build once per architecture. Only the runtime files enter the image.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/../../kernel/tools/env.sh"
stage=${1:?guest filesystem root required}
arch=${2:?aarch64 or x86_64 required}
case "$arch" in
    aarch64) target=arm64
        fuse_sum=7f8b68ebec858ca5d793de34aaaec98726ef1ab378f5ce1f898b3e731d90b6d4
        musl_sum=d7043c549029c98d438e9bc94213b006e5c88540eb58d1f5b0f0d1d56dbf9c98 ;;
    x86_64) target=amd64
        fuse_sum=6d65a96f7fdf2d1cb268d5a7cc96997188ea1e64283b34292d23ffefbb0c2e43
        musl_sum=d49d703392f1a6d2fe822db1b57e61735063077e1ad846d5f40d79fe507ec727 ;;
    *) echo "Unsupported ArtifactFS architecture: $arch" >&2; exit 2 ;;
esac
# 1.0.0-rc.10. The source archive includes go.sum for the build dependencies.
rev=2b87a48691ef4ae82d391b7bbe4976c06c7fadf7
cache=$vendor/downloads/artifact-fs
mkdir -p "$cache"
exec 9>"$cache/build.lock"
python3 -c 'import fcntl; fcntl.flock(9, fcntl.LOCK_EX)'
tmp=$(mktemp -d "$cache/.build.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
binary="$cache/$rev-go1.27.3-$arch"
src="$cache/$rev.tar.gz"
fetch_verified "https://codeload.github.com/cloudflare/artifact-fs/tar.gz/$rev" "$src" e6439d2ddcd0afc8c993cef698fc8f048b89afae35107a2a9b1a2c57c49ad92a
if [[ ! -x $binary ]]; then
    if [[ $(GOTOOLCHAIN=local go env GOVERSION 2>/dev/null || :) != go1.27.3 ]]; then
        case "$(uname -sm)" in
            'Linux x86_64') host=linux-amd64; sum=65efbc80fdc1fa2cd2631cad5b481777a68e8725f34e89f50fc6ac714e379b40 ;;
            'Linux aarch64') host=linux-arm64; sum=a06e99309dbcbdca1a8ccd2282c3ee146e55930886e26b4f1193269587165f49 ;;
            'Darwin arm64') host=darwin-arm64; sum=dd3908cf20959d798c1e06ebe5b72213f0505ce01373b40ce3110975a6cd99c2 ;;
            'Darwin x86_64') host=darwin-amd64; sum=b6f8e931e4ab497fcde6da8ae4499a58f9d258e55c8a80824a516eae5950a750 ;;
            *) echo "Install Go 1.27.3 on this build host" >&2; exit 2 ;;
        esac
        archive="go1.27.3.$host.tar.gz"
        fetch_verified "https://go.dev/dl/$archive" "$cache/$archive" "$sum"
        tar -xzf "$cache/$archive" -C "$tmp"
        export PATH="$tmp/go/bin:$PATH"
    fi
    tar -xzf "$src" -C "$tmp"
    (cd "$tmp/artifact-fs-$rev"; GOWORK=off GOTOOLCHAIN=local GOOS=linux GOARCH="$target" CGO_ENABLED=0 \
        go build -mod=readonly -trimpath -buildvcs=false -ldflags='-s -w' -o "$tmp/artifact-fs" ./cmd/artifact-fs)
    mv "$tmp/artifact-fs" "$binary"
fi
bin="$stage/usr/local/bin"
doc="$stage/usr/local/share/doc/artifact-fs"
mkdir -p "$bin" "$doc" "$stage/usr/local/libexec"
install -m 755 "$binary" "$stage/usr/local/libexec/artifact-fs"
tar -xzOf "$src" "artifact-fs-$rev/LICENSE" > "$doc/LICENSE"
cat > "$bin/artifact-fs" <<'SH'
#!/bin/sh
# The upstream Linux state directory is system-wide. Keep each user's mounts,
# credentials and cache under their own home unless explicitly configured.
export ARTIFACT_FS_ROOT="${ARTIFACT_FS_ROOT:-${XDG_DATA_HOME:-$HOME/.local/share}/artifact-fs}"
exec /usr/local/libexec/artifact-fs "$@"
SH
chmod 755 "$bin/artifact-fs"

# Go's FUSE transport locates fusermount3 through PATH. Carry the Alpine
# helper with its own libc; the guest may use glibc or Nix store paths.
base="https://dl-cdn.alpinelinux.org/alpine/v3.23/main/$arch"
fuse="$cache/$arch-fuse3-3.18.3-r0.apk"
musl="$cache/$arch-musl-1.2.5-r24.apk"
fetch_verified "$base/fuse3-3.18.3-r0.apk" "$fuse" "$fuse_sum"
fetch_verified "$base/musl-1.2.5-r24.apk" "$musl" "$musl_sum"
fetch_verified "https://raw.githubusercontent.com/ifduyue/musl/v1.2.5/COPYRIGHT" "$cache/musl-COPYRIGHT" f9bc4423732350eb0b3f7ed7e91d530298476f8fec0c6c427a1c04ade22655af
fetch_verified "https://raw.githubusercontent.com/libfuse/libfuse/fuse-3.18.3/GPL2.txt" "$cache/fuse-GPL2.txt" 8177f97513213526df2cf6184d8ff986c675afb514d4e68a404010521b880643
install -m 644 "$cache/musl-COPYRIGHT" "$cache/fuse-GPL2.txt" "$doc/"
python3 - "$arch" "$fuse" "$musl" "$tmp" <<'PY'
from pathlib import Path
import sys, tarfile
arch, fuse, musl, out = sys.argv[1:]
loader = f"/lib/ld-musl-{arch}.so.1"
def member(archive, name):
    with tarfile.open(archive, ignore_zeros=True) as apk:
        return apk.extractfile(name).read()
helper = member(fuse, "usr/bin/fusermount3")
old = loader.encode() + b"\0"
if helper.count(old) != 1:
    raise ValueError("unexpected fusermount3 interpreter")
Path(out, "fusermount3").write_bytes(helper.replace(old, b"/opt/kwfuse/ld.so\0".ljust(len(old), b"\0")))
Path(out, "ld.so").write_bytes(member(musl, loader[1:]))
PY
# Some exported VM rootfs trees give /opt mode 0555. Preserve that mode.
if [[ ! -d $stage/opt/kwfuse && -d $stage/opt && ! -w $stage/opt ]]; then
    (chmod u+w "$stage/opt"; trap 'chmod u-w "$stage/opt"' EXIT; mkdir "$stage/opt/kwfuse")
else
    mkdir -p "$stage/opt/kwfuse"
fi
install -m 755 "$tmp/ld.so" "$stage/opt/kwfuse/ld.so"
install -m 4755 "$tmp/fusermount3" "$bin/fusermount3"
