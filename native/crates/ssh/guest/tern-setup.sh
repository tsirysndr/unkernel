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
head -c "$1" >"$tmp/script"
[ "$(wc -c <"$tmp/script")" -eq "$1" ] || exit 1
code=0
(ulimit -f 2048; /bin/sh -s <"$tmp/script") >"$tmp/out" 2>"$tmp/err" || code=$?
printf '%s %s %s\n' "$code" "$(wc -c <"$tmp/out")" "$(wc -c <"$tmp/err")"
cat "$tmp/out" "$tmp/err"
