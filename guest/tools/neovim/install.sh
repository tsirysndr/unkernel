#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
here=$(CDPATH='' cd "$(dirname "$0")" && pwd)
dest=${1:?pass an image root, or / inside a BSD VM}
platform=${2:?pass aarch64, x86_64 or bsd}
cache=${3:-/var/cache/unkernel-neovim}
plugins=$dest/usr/local/share/unkernel/lazyvim
mkdir -p "$cache" "$plugins" "$dest/etc/xdg/nvim"
tmp=$(mktemp -d "$cache/.install.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
checksum() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
    elif command -v sha256 >/dev/null 2>&1; then sha256 -q "$1"
    else shasum -a 256 "$1" | cut -d' ' -f1
    fi
}
fetch() {
    file=$cache/$2
    if [ ! -f "$file" ] || [ "$(checksum "$file")" != "$1" ]; then
        curl -fsSL --retry 3 "$3" -o "$tmp/download"
        [ "$(checksum "$tmp/download")" = "$1" ] || { echo "Checksum mismatch for $3" >&2; exit 1; }
        mv "$tmp/download" "$file"
    fi
}
case "$platform" in
    aarch64|x86_64)
        set --
        while read -r sum url; do
            case "$sum" in \#*|"") continue ;; esac
            fetch "$sum" "$platform-${url##*/}" "$url"
            set -- "$@" "$file"
        done < "$here/$platform.lock"
        python3 "$here/linux.py" "$dest" "$platform" "$@"
        ;;
    bsd) ;; # Native package manager installs the editor.
    *) exit 2 ;;
esac
while read -r sum name url; do
    case "$sum" in \#*|"") continue ;; esac
    fetch "$sum" "${url##*/}.tar.gz" "$url"
    mkdir -p "$plugins/$name"
    tar -xzf "$file" --strip-components=1 -C "$plugins/$name"
done < "$here/plugins.lock"
install -m 644 "$here/init.lua" "$plugins/init.lua"
# Neovim 0.11 discovers init.vim in XDG_CONFIG_DIRS when user config is absent.
printf '%s\n' "lua dofile('/usr/local/share/unkernel/lazyvim/init.lua')" > "$dest/etc/xdg/nvim/init.vim"
