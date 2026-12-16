# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Source from interactive Bash to enable the usual sandbox tools in this shell.
case $- in *i*) ;; *) return ;; esac
[ -n "${BASH_VERSION-}" ] || return
[ "${_kw_repo_extras_pid-}" != "$BASHPID" ] || return
_kw_repo_extras_pid=$BASHPID
unset _kw_neofetch _kw_shell_tools
[ ! -f /etc/debian_version ] || . /run/kw-lower/kw/distro/etc/profile.d/kw-eza.sh
. /run/kw-lower/kw/distro/etc/profile.d/kw-zz-shell-tools.sh
. /run/kw-lower/kw/distro/etc/profile.d/kw-neofetch.sh
