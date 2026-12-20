#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Called once at boot. Run both services as the account that owns the sessions.
set -eu
if [ "${1:-}" != --user ] && [ -x /run/kw-lower/bin/busybox ]; then
    bb=/run/kw-lower/bin/busybox
    user=user
    read -r cmdline </proc/cmdline
    set -f
    for word in $cmdline; do
        case $word in kw.user=*) user=${word#kw.user=} ;; esac
    done
    case $user in ""|-*) exit 1 ;; esac
    exec "$bb" su -s /run/kw-lower/bin/sh "$user" -c 'exec /usr/local/libexec/start-tern --user'
fi
: "${HOME:=/root}"
export HOME
cd "$HOME"
umask 077
state=${XDG_STATE_HOME:-$HOME/.local/state}/unkernel-tern
mkdir -p "$state"
/usr/local/bin/tern daemon </dev/null >"$state/daemon.log" 2>&1 &
/usr/local/bin/tern remote serve --user </dev/null >"$state/remote.log" 2>&1 &
