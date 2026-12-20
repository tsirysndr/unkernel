# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Gentoo execs a second login Bash on the same PTY. Its PID survives exec.
case $- in
*i*)
    if [ -t 1 ] && [ -z "${_kw_neofetch-}" ] && [ "${_kw_neofetch_pid-}" != "$$" ]; then
        export _kw_neofetch_pid=$$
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
