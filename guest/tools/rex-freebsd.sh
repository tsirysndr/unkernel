#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# pam_xdg removes the login's runtime directory when its last PTY closes.
# Let Rex use its per-user state directory for the long-lived server socket.
unset XDG_RUNTIME_DIR
if [ "${1-}" = __unkernel_boot ]; then
    # Run as the console user, including when rc starts us. An unclean guest
    # shutdown can leave yesterday's socket inode on the persistent disk.
    run=$HOME/.local/state/rex/run
    umask 077
    mkdir -p "$run" || exit 1
    # Some guest sockstat builds omit Unix listeners. Also recognize the
    # foreground process while it is restoring saved sessions before binding.
    if pgrep -U "$(id -u)" -lf '^(/usr/local/libexec/)?rex server run ' |
        awk -v addr="unix://$run/server.sock" '$5 == "--listen" && $6 == addr {found=1} END {exit !found}'; then
        exit 0
    fi
    if [ -S "$run/server.sock" ]; then
        listeners=$(sockstat -u -l) || exit 1
        if printf '%s\n' "$listeners" | awk -v s="$run/server.sock" '$NF == s {found=1} END {exit !found}'; then
            exit 0
        fi
        rm -f "$run/server.sock" || exit 1
    fi
    export GOMAXPROCS=1
    exec /usr/local/libexec/rex server run --listen "unix://$run/server.sock"
fi
if [ "${1-}" = __internal ] && [ "${2-}" = autostart-status ]; then
    run=$HOME/.local/state/rex/run
    # Start before discovery so a stalled server cannot suppress its monitor.
    if (umask 077 && mkdir -p "$run"); then
        /usr/sbin/daemon -f /usr/bin/lockf -s -t 0 "$run/health.lock" /usr/local/libexec/rex-health
    fi
    # Allow an emulated cold start to complete before discovery retries.
    set -- --timeout 4m "$@"
fi
exec /usr/local/libexec/rex "$@"
