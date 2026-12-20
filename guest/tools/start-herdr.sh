#!/run/kw-lower/bin/busybox sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina

[ ! -x /usr/local/libexec/start-tern ] || /usr/local/libexec/start-tern

herdr=/usr/local/bin/herdr
[ -x "$herdr" ] || exit 0

bb=/run/kw-lower/bin/busybox
user=user
read -r cmdline </proc/cmdline
set -f
for word in $cmdline; do
    case $word in
        kw.user=*) user=${word#kw.user=} ;;
    esac
done
case $user in ""|-*) user=user ;; esac
"$bb" id -u "$user" >/dev/null 2>&1 || user=user
"$bb" id -u "$user" >/dev/null 2>&1 || exit 0

# Start the normal per-user socket without delaying the console or kwtty.
log=/run/kw-herdr.log
(umask 077; : >"$log") || exit 0
(
    export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
    exec "$bb" su -s /run/kw-lower/bin/sh "$user" -c 'cd "$HOME" && exec /usr/local/bin/herdr server'
) </dev/null >>"$log" 2>&1 &
exit 0
