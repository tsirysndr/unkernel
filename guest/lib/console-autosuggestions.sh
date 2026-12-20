# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
case $- in
*i*)
    if [ -t 0 ] && [ -t 1 ]; then
        if [ -n "${ZSH_VERSION-}" ]; then
            typeset -f _zsh_autosuggest_start >/dev/null ||
                . /usr/local/share/zsh-autosuggestions/zsh-autosuggestions.zsh
        elif [ -n "${BASH_VERSION-}" ] && ! type bash_autosuggestions >/dev/null 2>&1; then
            # Fetch the default history suggestion without forking on each key.
            : "${BASH_AUTOSUGGEST_USE_ASYNC:=0}"
            . /usr/local/lib/bash-autosuggestions/bash-autosuggestions.bash
        fi
    fi
    ;;
esac
