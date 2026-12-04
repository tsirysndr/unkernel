# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
case $- in
*i*) if [ -n "${BASH_VERSION-}" ] && [ -z "${BLE_VERSION-}" ] && [ -t 0 ] && [ -t 1 ]; then
         export LANG=${LANG:-C.UTF-8}
         if (umask 077 && mkdir -p "${XDG_CACHE_HOME:-$HOME/.cache}"); then
             . /usr/local/share/blesh/ble.sh
         fi
     fi ;;
esac
