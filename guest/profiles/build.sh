#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina

# Build one worker image in a disposable Linux ARM64 build container.
# Pass the Debian EROFS image and output directory as the second and third arguments.
set -euo pipefail
. "$(dirname "$0")/../lib/env.sh"
name=${1:?expected guest profile}
base=$(realpath "${2:?expected Debian EROFS image}")
out=$(realpath -m "${3:?expected output directory}")
case "$name" in codex|claude|opencode|kiro|hermes|openclaw) ;; *) exit 2 ;; esac
[ "$(uname -sm)" = "Linux aarch64" ] && [ "$(id -u)" = 0 ] || { echo "run in an ARM64 Linux build container as root" >&2; exit 1; }
tools=$("$guest/tools/erofs-utils.sh")
mkdir -p "$out"
work=$(mktemp -d)
image=$(mktemp "$out/.$name.XXXXXX")
trap 'rm -rf "$work"; rm -f "$image"' EXIT
stage=$work/root
"$tools/fsck.erofs" --extract="$stage" "$base" >/dev/null
[ "$(cat "$stage/usr/lib/kw-distro")" = debian ]
bin="$stage/usr/local/bin"
platform=debian
if [[ ! -x $stage/usr/bin/git || ! -x $stage/usr/bin/tig || ! -x $stage/usr/bin/tmux || ! -x $stage/usr/bin/perl ]]; then
    platform=linux
fi
"$guest/tools/install-console-tools.sh" "$stage" "$platform" /root /home/user /etc/skel
"$guest/tools/install-dev-tools.sh" "$stage" linux
"$guest/tools/install-rex.sh" "$stage" linux-arm64
"$guest/tools/install-blesh.sh" "$stage"
"$guest/tools/install-shell-tools.sh" "$stage" linux
install -m 644 "$guest/lib/console-shell-tools.sh" "$stage/etc/profile.d/kw-zz-shell-tools.sh"
cache="$build/agent-downloads"
get() {
    archive="$cache/$1"
    fetch_verified "$2" "$archive" "$3"
}
cmd=$name
case "$name" in
codex)
    get codex-0.174.0.tgz https://github.com/openai/codex/releases/download/rust-v0.174.0/codex-aarch64-unknown-linux-musl.tar.gz 0e9d1672dababe7ff0acdb78126d44faefaba7481805e7f1adad6f96e371275f
    tar -xzOf "$archive" codex-aarch64-unknown-linux-musl > "$bin/codex"
    ;;
claude)
    get claude-2.1.332.zst https://downloads.claude.ai/claude-code-releases/2.1.332/linux-arm64/claude.zst b76015ad1663566187a721e5641f6190722c0d2f95bfc35ff42ef4781fae0fa3
    zstd -dc "$archive" > "$bin/claude"
    echo "50c305fcb8912851ce774429131d94ed6f84edbe3d8d0ed7a59dade5d893acc0  $bin/claude" | sha256sum -c -
    ;;
opencode)
    get opencode-2.4.4.tgz https://registry.npmjs.org/@opencode/cli-linux-arm64/-/cli-linux-arm64-2.4.4.tgz 442f7da51e81ce8e56a3006452e5a1dd6d9cfdf0057e094023bbc0c978c04d45
    tar -xzOf "$archive" package/bin/opencode > "$bin/opencode"
    ;;
kiro)
    cmd=kiro-cli
    get kiro-3.8.2.tgz https://prod.download.cli.kiro.dev/stable/3.8.2/kirocli-aarch64-linux.tar.gz 9c7845697cb20c2024dcba38e73f330336a6d9aaad44b955da0495f7aff0c7b7
    tar -xzOf "$archive" kirocli/bin/kiro-cli > "$bin/kiro-cli"
    ;;
openclaw)
    get node-24.23.0.tar.xz https://nodejs.org/dist/v24.23.0/node-v24.23.0-linux-arm64.tar.xz 2887a787e600588c0bac69748f8544b5627aff1e6957634225e6f59940297d7b
    mkdir "$work/node"
    tar -xJf "$archive" --strip-components=1 -C "$work/node"
    PATH="$work/node/bin:$PATH" npm install --cache "$work/npm-cache" --prefix "$stage/opt/openclaw" --omit=dev --no-audit --no-fund openclaw@2026.12.2
    install "$work/node/bin/node" "$bin/node"
    ln -s /opt/openclaw/node_modules/.bin/openclaw "$bin/openclaw"
    ;;
hermes)
    get uv-0.13.13.tar.gz https://github.com/astral-sh/uv/releases/download/0.13.13/uv-aarch64-unknown-linux-musl.tar.gz f6eab0649a3544e687ef5ecacac27130054fbbb53251f9bc97302bd10cd95fbe
    tar -xzf "$archive" -C "$work" --strip-components=1 uv-aarch64-unknown-linux-musl/uv
    # Keep the installation prefix stable for Python's interpreter and console entry points.
    prefix=/opt/unkernel-hermes
    mkdir "$prefix"
    git clone --depth 1 --branch v0.23.6 https://github.com/NousResearch/hermes-agent.git "$prefix/src"
    UV_PYTHON_INSTALL_DIR="$prefix/python" UV_CACHE_DIR="$work/uv-cache" UV_LINK_MODE=copy \
        "$work/uv" sync --directory "$prefix/src" --locked --no-dev --python 3.14
    rm -rf "$prefix/src/.git"
    mkdir -p "$stage/opt"
    mv "$prefix" "$stage/opt/"
    ln -s "$prefix/src/.venv/bin/hermes" "$bin/hermes"
    ;;
esac
[ -L "$bin/$cmd" ] || chmod 755 "$bin/$cmd"
echo "$name" > "$stage/usr/lib/kw-distro"
printf '%s-%s\n' "$name" "$(cat "$stage/usr/lib/kw-image")" > "$work/image-id"
mv "$work/image-id" "$stage/usr/lib/kw-image"
"$tools/mkfs.erofs" --quiet -L kwroot -zzstd,level=8 -C131072 "$image" "$stage"
"$tools/fsck.erofs" "$image"
chmod 444 "$image"
mv -f "$image" "$out/$name.erofs"
