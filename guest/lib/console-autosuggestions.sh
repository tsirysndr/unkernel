# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
case $- in
*i*)
    if [ -t 0 ] && [ -t 1 ]; then
        if [ -n "${ZSH_VERSION-}" ]; then
            typeset -f _zsh_autosuggest_start >/dev/null ||
                . /usr/local/share/zsh-autosuggestions/zsh-autosuggestions.zsh
        elif [ -n "${BASH_VERSION-}" ] && ! type bash_autosuggestions >/dev/null 2>&1; then
            if [ -f /etc/gentoo-release ] && [ -x /usr/local/bin/bash ] &&
               [ "$BASH" != /usr/local/bin/bash ] &&
               [ "$BASH" != /usr/local/lib/unkernel-bash/bash ]; then
                # Preserve login startup and bash -ic commands across the handoff.
                if [ -n "${BASH_EXECUTION_STRING+x}" ]; then
                    if shopt -q login_shell; then exec /usr/local/bin/bash -lic "$BASH_EXECUTION_STRING" "$0" "$@"; fi
                    exec /usr/local/bin/bash -ic "$BASH_EXECUTION_STRING" "$0" "$@"
                fi
                if shopt -q login_shell; then exec /usr/local/bin/bash -li; fi
                exec /usr/local/bin/bash -i
            fi
            # Fetch the default history suggestion without forking on each key.
            : "${BASH_AUTOSUGGEST_USE_ASYNC:=0}"
            . /usr/local/lib/bash-autosuggestions/bash-autosuggestions.bash
        fi
    fi
    ;;
esac
