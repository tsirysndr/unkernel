#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# The gateway gives each SSH setup channel its own guest PTY. Preserve the
# script's stdin, stdout, stderr and exit status without terminal transforms.
set -eu
case ${1:-} in ''|*[!0-9]*) exit 2 ;; esac
[ "$1" -le 131072 ] || exit 2
umask 077
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
stty raw -echo
printf '\036TERN_READY\037'
if [ "${2:-0}" -gt 0 ]; then head -c "$2" >"$tmp/owner"; fi
head -c "$1" >"$tmp/script"
[ "$(wc -c <"$tmp/script")" -eq "$1" ] || exit 1
code=0
(ulimit -f 2048; /bin/sh -s <"$tmp/script") >"$tmp/out" 2>"$tmp/err" || code=$?
if [ -s "$tmp/owner" ] && [ "$code" = 0 ] && command -v tern >/dev/null && grep -q '^@os=' "$tmp/out"; then
    policy=${XDG_CONFIG_HOME:-$HOME/.config}/unkernel-tern-owner
    user=$(id -un)
    case "$user" in *[!a-zA-Z0-9_-]*|'') exit 1 ;; esac
    mkdir -p "$policy"
    cp "$tmp/owner" "$tmp/authorized_keys"
    printf '\n' >>"$tmp/authorized_keys"
    printf '[[allow]]\nmethod = "ssh-key"\nidentity = "SHA256:%s"\nusers = ["%s"]\n' "$3" "$user" >"$tmp/access.toml"
    for file in authorized_keys access.toml; do
        dest=$(mktemp "$policy/$file.XXXXXX")
        cat "$tmp/$file" >"$dest"
        mv "$dest" "$policy/$file"
    done
    if ! pgrep -u "$(id -u)" -f 'tern remote serve .*0[.]0[.]0[.]0:18377' >/dev/null; then
        nohup tern remote serve --user --listen 0.0.0.0:18377 --relay none --access "$policy/access.toml" --authorized-keys "$policy/authorized_keys" </dev/null >"$policy/direct.log" 2>&1 &
    fi
    printf '@unkernel_direct=ready\n' >>"$tmp/out"
fi
printf '%s %s %s\n' "$code" "$(wc -c <"$tmp/out")" "$(wc -c <"$tmp/err")"
cat "$tmp/out" "$tmp/err"
