#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Build ble.sh's caches for the sandbox user at image build time. ble.sh
# writes them under /usr/local/share/blesh/cache.d/UID on the first
# interactive prompt. That directory is not part of the /home backup, so
# without this every fresh container rebuilds them before its first prompt,
# which takes several seconds on a quarter vCPU. TERM is the gateway's.
set -euo pipefail
uid=$(id -u user)
cache=/usr/local/share/blesh/cache.d/$uid
# ble.sh creates cache.d sticky and world-writable, like /tmp.
mkdir -p "$cache"
chmod 1777 "${cache%/*}"
chown user: "$cache"
# An interactive login on a pseudo-terminal loads and attaches ble.sh, then
# exits once the prompt has had time to build the key maps and binders.
# util-linux script provides the terminal; Fedora ships it separately and
# NixOS's script is busybox's, so fall back to busybox, which every bsdkrun
# image carries.
if script --version 2>/dev/null | grep -q util-linux; then
    pty="script -qfec"
else
    pty="$(command -v busybox) script -qfc"
fi
su - user -s /bin/bash -c "export TERM=xterm-256color; (sleep 60; echo exit) | $pty 'bash -li' /dev/null" >/dev/null 2>&1 || :
for file in decode.cmap.gdict.xterm-256color.dump keymap.emacs term.xterm-256color; do
    [ -s "$cache/$file" ] || { echo "ble.sh did not build $cache/$file" >&2; ls -la "$cache" >&2; exit 1; }
done
