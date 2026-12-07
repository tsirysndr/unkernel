#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
. "$here/../../kernel/tools/env.sh"
dest=${1:?image root required}
platform=${2:?guest platform required}
shift 2
cache=$vendor/downloads/guest-vcs
rev=58a3dcc0d718ec0fa1c0d5a2fddd640a1ad7a5b7
fetch_verified "https://codeload.github.com/gpakosz/.tmux/tar.gz/$rev" "$cache/oh-my-tmux-$rev.tar.gz" \
    5189baec2b8ba2cea62008faf959b1ea20fd394b09a277e0c78d61a8d092390c
share=/usr/local/share/oh-my-tmux
mkdir -p "$dest$share"
for file in .tmux.conf .tmux.conf.local LICENSE.MIT; do
    tar -xzOf "$cache/oh-my-tmux-$rev.tar.gz" ".tmux-$rev/$file" > "$dest$share/$file"
done
for home in "$@"; do
    mkdir -p "$dest$home"
    for file in .tmux.conf .tmux.conf.local; do
        if [[ ! -e $dest$home/$file && ! -L $dest$home/$file ]]; then
            ln -s "$share/$file" "$dest$home/$file"
        fi
    done
done
case "$platform" in
    bsd|debian) exit 0 ;; # The guest package manager supplies the binaries.
    linux|starnix)
        archives=()
        while read -r digest filename; do
            [[ $digest == \#* ]] && continue
            fetch_verified "https://dl-cdn.alpinelinux.org/alpine/v3.23/main/aarch64/$filename" "$cache/$filename" "$digest"
            archives+=("$cache/$filename")
        done < "$here/git-tools-apks"
        if [[ ! -x $dest/usr/bin/perl ]]; then
            for pin in \
                '804b7ace03c76950d1cff6653480249bee38a98f249b16a5962c095201916106 perl-5.42.2-r0.apk' \
                'ccd478f4d5346a25911d4ee977690e2695e0ca3acf3e6b1a8c1300b2f4311e2f libbz2-1.0.8-r6.apk'; do
                read -r digest filename <<< "$pin"
                fetch_verified "https://dl-cdn.alpinelinux.org/alpine/v3.23/main/aarch64/$filename" "$cache/$filename" "$digest"
                archives+=("$cache/$filename")
            done
        fi
        python3 "$here/linux-console-tools.py" "$dest" "${archives[@]}"
        ;;
    darwin) ;;
    *) echo "unknown console tools platform: $platform" >&2; exit 2 ;;
esac
