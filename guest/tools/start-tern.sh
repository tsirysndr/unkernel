#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Called once at boot. Run both services as the account that owns the sessions.
set -eu
if [ "${1:-}" != --user ] && [ "${1:-}" != --check ] && [ -x /run/kw-lower/bin/busybox ]; then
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
# Check the new listener asynchronously so a relay outage cannot block login.
# The authorized client verifies endpoint registration with a real window list.
check_listener() {
    attempt=0
    while [ "$attempt" -lt 6 ]; do
        if timeout 10 /usr/local/bin/tern remote doctor --host --mode user >"$state/doctor.log" 2>&1 &&
           grep -Eq '^ok[[:space:]]+udp[[:space:]]' "$state/doctor.log" &&
           grep -Eq '^ok[[:space:]]+relay[[:space:]]' "$state/doctor.log"; then
            echo "Listener and relay HTTPS checks passed"
            return 0
        fi
        attempt=$((attempt + 1))
        sleep 3
    done
    echo "Tern readiness timed out; see doctor.log"
    return 1
}
if [ "${1:-}" = --check ]; then
    check_listener
    exit $?
fi
/usr/local/bin/tern daemon </dev/null >"$state/daemon.log" 2>&1 &
policy=${XDG_CONFIG_HOME:-$HOME/.config}/unkernel-tern-owner
set -- --user
if [ -d "$policy" ]; then
    # One policy for both paths. An incomplete enrollment must fail closed.
    test -s "$policy/access.toml" && test -s "$policy/authorized_keys" || exit 1
    set -- "$@" --access "$policy/access.toml" --authorized-keys "$policy/authorized_keys"
    /usr/local/bin/tern remote serve "$@" --listen 0.0.0.0:18377 --relay none </dev/null >"$state/direct.log" 2>&1 &
fi
/usr/local/bin/tern remote serve "$@" </dev/null >"$state/remote.log" 2>&1 &
check_listener </dev/null >"$state/readiness.log" 2>&1 &
