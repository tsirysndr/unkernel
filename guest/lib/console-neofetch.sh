# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Once per shell: some systems (Fedora's bashrc) source profile.d twice.
case $- in
*i*)
    if [ -t 1 ] && [ -z "${_kw_neofetch-}" ]; then
        _kw_neofetch=1
        for neofetch_path in /usr/local/bin/neofetch /usr/pkg/bin/neofetch; do
            if [ -x "$neofetch_path" ]; then
                "$neofetch_path"
                break
            fi
        done
        unset neofetch_path
    fi
    ;;
esac
