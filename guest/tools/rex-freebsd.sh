#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# pam_xdg removes the login's runtime directory when its last PTY closes.
# Let Rex use its per-user state directory for the long-lived server socket.
unset XDG_RUNTIME_DIR
exec /usr/local/libexec/rex "$@"
