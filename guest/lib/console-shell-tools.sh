# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Once per shell: some systems (Fedora's bashrc) source profile.d twice.
case $- in
*i*)
    if [ -z "${_kw_shell_tools-}" ]; then
        _kw_shell_tools=1
        if [ -n "${BASH_VERSION-}" ] && [ -t 0 ] && [ -t 1 ]; then
            eval "$(atuin init bash)"
        fi
        if command -v zoxide >/dev/null 2>&1; then
            if [ -n "${BASH_VERSION-}" ]; then
                eval "$(zoxide init bash)"
            else
                eval "$(zoxide init posix --hook prompt)"
            fi
        fi
    fi
    ;;
esac
