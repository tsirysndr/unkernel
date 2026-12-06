#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# pam_xdg removes the login's runtime directory when its last PTY closes.
# Let Rex use its per-user state directory for the long-lived server socket.
unset XDG_RUNTIME_DIR
if [ "${1-}" = __internal ] && [ "${2-}" = autostart-status ]; then
    run=$HOME/.local/state/rex/run
    # Start before discovery so a stalled server cannot suppress its monitor.
    if (umask 077 && mkdir -p "$run"); then
        /usr/sbin/daemon -f /usr/bin/lockf -s -t 0 "$run/health.lock" /usr/local/libexec/rex-health
    fi
fi
exec /usr/local/libexec/rex "$@"
