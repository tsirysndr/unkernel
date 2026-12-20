#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Install ARM64 release binaries without running target programs on the builder.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?image root required}
platform=${2:?platform required}
bin=$dest/usr/local/bin
mkdir -p "$bin"
case "$platform" in
    darwin)
        rg_target=aarch64-apple-darwin
        rg_sum=5a145656d5067144001bfce6648767fd3254599aa736f1ffdb7fb907760b8ca1
        fzf_target=darwin_arm64
        fzf_sum=1e76698eb481436e42119bea6aa6e2bd9552ff090789d769c286e3c3a4e0ded6
        bun_target=darwin-aarch64
        bun_sum=b5d6bc2e13caf14e57c89661e89efd073ff16165b41bfe43882616410609cd10 ;;
    linux|linux-musl|starnix)
        rg_target=aarch64-unknown-linux-musl
        rg_sum=374f1886be881e8e8683d7107278f7af1b6017fda75eb97de71f5783f42b0110
        fzf_target=linux_arm64
        fzf_sum=bd0717badb6a5620387e014bb94209aac4d9eab6ab77b5348eabb0833aeb4d59
        bun_target=linux-aarch64
        bun_sum=18656a3bf0ea5641f5796ae4213b75255579a70a0fded2f337933785568cdf84
        if [[ $platform == linux-musl ]]; then
            bun_target=linux-aarch64-musl
            bun_sum=d655765d3a0c0fdf707e27c7aa1a4f2c84f1bbc1f759db7e6e3d3c5be414396c
        fi ;;
    *) echo "unsupported guest tool platform: $platform" >&2; exit 2 ;;
esac
# The caller passes a versioned filename for caches even when the upstream
# release uses the same asset name for every version (Bun).
release_file() {
    local repo=$1 tag=$2 name=$3 sum=$4 cache=${5:-$3}
    archive=$vendor/downloads/$cache
    fetch_verified "https://github.com/$repo/releases/download/$tag/$name" "$archive" "$sum"
}
uv_version=0.13.13
if [[ $platform == darwin ]]; then
    uv_dir=uv-aarch64-apple-darwin
    uv_sum=9e859ab62a9ad9a37ad8f33bb6982fd1529f1d6cd166355b77eb30fec703a5e5
else
    uv_dir=uv-aarch64-unknown-linux-musl
    uv_sum=f6eab0649a3544e687ef5ecacac27130054fbbb53251f9bc97302bd10cd95fbe
fi
release_file astral-sh/uv "$uv_version" "$uv_dir.tar.gz" "$uv_sum" "$uv_version-$uv_dir.tar.gz"
for cmd in uv uvx; do
    tar -xzOf "$archive" "$uv_dir/$cmd" > "$bin/$cmd"
    chmod 755 "$bin/$cmd"
done
gh_version=2.106.1
if [[ $platform == darwin ]]; then
    gh_dir=gh_${gh_version}_macOS_arm64
    release_file cli/cli "v$gh_version" "$gh_dir.zip" 629e8b6ea3d0e915091e65ef6477515c839885eba7c188383dc8773702c746d1
    unzip -p "$archive" "$gh_dir/bin/gh" > "$bin/gh"
else
    gh_dir=gh_${gh_version}_linux_arm64
    release_file cli/cli "v$gh_version" "$gh_dir.tar.gz" b661012cb007e5bb27ddc95946c1a4280d266f93af0c99cae7623b7480b72024
    tar -xzOf "$archive" "$gh_dir/bin/gh" > "$bin/gh"
fi
chmod 755 "$bin/gh"
rg_dir=ripgrep-16.0.0-$rg_target
release_file BurntSushi/ripgrep 16.0.0 "$rg_dir.tar.gz" "$rg_sum"
tar -xzOf "$archive" "$rg_dir/rg" > "$bin/rg"
release_file junegunn/fzf v0.75.0 "fzf-0.75.0-$fzf_target.tar.gz" "$fzf_sum"
tar -xzOf "$archive" fzf > "$bin/fzf"
release_file oven-sh/bun bun-v1.4.5 "bun-$bun_target.zip" "$bun_sum" "bun-v1.4.5-bun-$bun_target.zip"
python3 - "$archive" "bun-$bun_target/bun" "$bin/bun" <<'PY'
import shutil, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as archive, archive.open(sys.argv[2]) as src, open(sys.argv[3], "wb") as dst:
    shutil.copyfileobj(src, dst)
PY
chmod 755 "$bin"/{rg,fzf,bun}
ln -sfn bun "$bin/bunx"
# The ARM64 Cursor bundle includes a private glibc for Alpine and NixOS.
# Keep the versioned program and its native modules together.
if [[ $platform == linux || $platform == linux-musl ]]; then
    "$(dirname "$0")/install-vcs-tools.sh" "$dest" aarch64
    cursor_version=2026.12.15-99da7c2
    cursor_digest=c5532ce6ae0d3c4f4a492b3bbfbf0e4e0c25f1793a4b4d103bfe673c2b3463e0
    cursor_file=cursor-$cursor_digest.tar.gz
    cursor_root=/usr/local/libexec/cursor
    fetch_verified "https://try-images.tsiry-sandratraina.com/tools/$cursor_file" \
        "$vendor/downloads/$cursor_file" "$cursor_digest"
    mkdir -p "$dest$cursor_root"
    tar -xzf "$vendor/downloads/$cursor_file" -C "$dest$cursor_root"
    cat >"$bin/cursor-agent" <<SH
#!/bin/sh
exec "$cursor_root/cursor-$cursor_version/cursor-agent" "\$@"
SH
    chmod 755 "$bin/cursor-agent"
    ln -sfn cursor-agent "$bin/agent"
    copilot_platform=glibc
    if [[ $platform == linux-musl ]]; then copilot_platform=musl; fi
    if [[ -d $dest/nix/store ]]; then copilot_platform=nixos; fi
    COPILOT_NODE="$cursor_root/cursor-$cursor_version/node" COPILOT_GLIBC_DIR="$cursor_root/lib" \
        "$(dirname "$0")/install-copilot.sh" "$dest" aarch64 "$copilot_platform"
    STENCIL_GLIBC_DIR="$cursor_root/lib" "$(dirname "$0")/install-stencil.sh" "$dest" aarch64 "$copilot_platform"
fi
if [[ $platform != darwin ]]; then
    herder_dir=herder-0.27.3-aarch64-unknown-linux-musl
    release_file herder-sh/herder v0.27.3 "$herder_dir.tar.gz" 5bba540a6e8c68129804765f884a44b70150db74d65a5ee111feda26e6062e55
    tar -xzOf "$archive" "$herder_dir/herder" > "$bin/herder"
    chmod 755 "$bin/herder"
    release_file jdx/mise v2026.12.3 mise-v2026.12.3-linux-arm64-musl.tar.xz 6531c55e9d0959cb958a87bf3511a46ed91a9c9c0e4d56343c4f75e97935fda3
    tar -xJOf "$archive" mise/bin/mise > "$bin/mise"
    chmod 755 "$bin/mise"
fi
