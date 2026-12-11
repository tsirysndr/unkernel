#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# ble.sh for interactive bash: loaded first in /etc/bash.bashrc, so that
# atuin and zoxide (/etc/profile.d) hook into it, and attached at the end of
# each ~/.bashrc. Runs from the staging tree of the Dockerfile.
set -euo pipefail
"$(dirname "$0")/../guest/tools/install-blesh.sh" /
load='[[ $- == *i* && -r /usr/local/share/blesh/ble.sh ]] && source /usr/local/share/blesh/ble.sh --attach=none'
attach='[[ ! ${BLE_VERSION-} ]] || ble-attach'
if ! grep -Fqx "$load" /etc/bash.bashrc; then
    { printf '%s\n' '# unkernel: ble.sh line editing (attached at the end of ~/.bashrc)' "$load"; cat /etc/bash.bashrc; } > /tmp/bash.bashrc
    cat /tmp/bash.bashrc > /etc/bash.bashrc
    rm /tmp/bash.bashrc
fi
for rc in /etc/skel/.bashrc /root/.bashrc /home/user/.bashrc; do
    [[ -f $rc ]] || continue
    grep -Fqx "$attach" "$rc" || printf '\n%s\n' "$attach" >> "$rc"
done
