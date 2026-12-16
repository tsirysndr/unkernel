# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
if [ -f /etc/debian_version ]; then
    # Debian's .bashrc can set a color alias before sourcing this file.
    unalias ls 2>/dev/null || :
else
    . /run/kw-lower/kw/distro/etc/profile.d/kw-eza.sh
fi
