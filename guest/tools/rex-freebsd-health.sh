#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# The discovery wrapper runs one monitor per console account under lockf.
set -eu
PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin
export PATH
unset XDG_RUNTIME_DIR
run=$HOME/.local/state/rex/run
socket=$run/server.sock
marker=$run/health-recovery
last=$run/health-last-restart
rex=/usr/local/libexec/rex

daemon_pid() {
    pgrep -U "$(id -u)" -lf "^rex server run " | awk -v addr="unix://$socket" '
        $5 == "--listen" && $6 == addr {print $1}'
}

probe() {
    timeout -f -k 2 20 "$rex" -S "$socket" --timeout 15s api call server.status >/dev/null
}

start_server() {
    # FreeBSD timeout otherwise waits for, then kills, the new daemon too.
    timeout -f -k 2 250 "$rex" --timeout 4m __internal autostart-status >/dev/null || return 1
    probe || return 1
    logger -t rex-health 'FreeBSD Rex recovery verified by server.status'
}

check_server() {
    pid=$(daemon_pid)
    if [ -z "$pid" ]; then
        # Retry an interrupted recovery, but never start an unused server.
        [ -e "$marker" ] || exit 0
        start_server || return 1
        rm -f "$marker"
        return 0
    fi
    case "$pid" in *[!0-9]*) exit 1 ;; esac
    for attempt in 1 2 3; do
        if probe; then rm -f "$marker"; return 0; fi
        [ "$attempt" = 3 ] || sleep 10
        [ "$(daemon_pid)" = "$pid" ] || return 0
    done
    # Cap disruptive recovery attempts during sustained resource pressure.
    if [ -f "$last" ] && [ -n "$(find "$last" -mmin -10 -print)" ]; then return 0; fi
    touch "$last" "$marker" || return 1
    logger -t rex-health "Three server.status probes failed for pid $pid; requesting termination"
    procstat -t "$pid" | logger -t rex-health
    [ "$(daemon_pid)" = "$pid" ] || return 0
    kill -TERM "$pid" || return 1
    for _ in 1 2 3 4 5; do
        sleep 3
        [ "$(daemon_pid)" = "$pid" ] || break
    done
    if [ "$(daemon_pid)" = "$pid" ]; then
        kill -KILL "$pid"
        sleep 1
    fi
    start_server || return 1
    rm -f "$marker"
}

while sleep 120; do
    check_server || logger -t rex-health "FreeBSD Rex recovery failed; will retry"
done
