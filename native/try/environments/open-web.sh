#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run as the login user. Never overwrite a project on reconnect.
set -euo pipefail
case ${1:-status} in
    laravel|rails|symfony|workerd) env_name=$1; action=${2:-open} ;;
    *) project=${PWD#"$HOME/projects/"}; env_name=${project%%/*}; action=${1:-status} ;;
esac
case "$action" in open|start|stop|restart|logs|status) ;; *) exit 2 ;; esac
case "$env_name" in laravel|rails|symfony|workerd) ;; *) echo "Run sandbox-dev inside a starter project, or pass its name first." >&2; exit 2 ;; esac
mkdir -p "$HOME/projects"
cd "$HOME/projects"
exec 9>".${env_name}.lock"
flock 9
cd "$env_name"
state="$HOME/.local/state/unkernel-dev"
mkdir -p "$state"
pidfile="$state/$env_name.pid"
log="$state/$env_name.log"
start_ticks() {
    local stat rest
    local -a fields
    IFS= read -r stat <"/proc/$1/stat" || return 1
    rest=${stat##*) }
    # starttime is field 22, or 20 after stripping pid and comm.
    read -ra fields <<< "$rest"
    printf '%s' "${fields[19]}"
}
running() {
    [[ -r "$pidfile" ]] && read -r pid ticks < "$pidfile" &&
        [[ $pid =~ ^[1-9][0-9]*$ && -r /proc/$pid/stat ]] &&
        [[ "$(readlink "/proc/$pid/cwd")" == "$PWD" ]] &&
        [[ "$(start_ticks "$pid")" == "$ticks" ]]
}
case "$action" in
    logs) [[ ! -f "$log" ]] || tail -c 8192 "$log"; exit 0 ;;
    status) if running; then echo Running; else echo Stopped; fi; exit 0 ;;
    stop|restart)
        if running; then
            kill -TERM -- "-$pid"
            for _ in {1..50}; do running || break; sleep .1; done
            if running; then echo 'Server is still stopping.' >&2; exit 1; fi
        fi
        rm -f "$pidfile"
        if [[ $action == stop ]]; then touch "$state/$env_name.stopped"; exit 0; fi ;;
esac
if [[ $action == open && -f "$state/$env_name.stopped" ]]; then exit 0; fi
rm -f "$state/$env_name.stopped"
if [[ ! -e "$state/$env_name.ready" ]]; then
    case "$env_name" in
        laravel)
            if [[ ! -f .env ]]; then cp .env.example .env; fi
            if ! grep -q '^APP_KEY=base64:' .env; then php artisan key:generate; fi
            touch database/database.sqlite
            php artisan migrate --force ;;
        symfony)
            if [[ ! -e .env.local ]]; then
                (umask 077; echo "APP_SECRET=$(php -r 'echo bin2hex(random_bytes(32));')" >.env.local)
            fi
            php bin/console dbal:run-sql 'SELECT 1' ;;
        rails) bin/rails db:prepare ;;
    esac
    touch "$state/$env_name.ready"
fi
# A kernel-owned lifetime lock avoids duplicate listeners after reconnect.
exec 8>"$HOME/.local/state/unkernel-dev/$env_name.server"
if flock -n 8; then
    case "$env_name" in
        workerd) command=(/usr/local/bin/workerd serve config.capnp) ;;
        rails) command=(bin/rails server -b 127.0.0.1 -p 8000) ;;
        laravel) command=(php artisan serve --host=127.0.0.1 --port=8000 --tries=1) ;;
        symfony) command=(php -S 127.0.0.1:8000 -t public public/index.php) ;;
    esac
    setsid "${command[@]}" 9>&- </dev/null >>"$log" 2>&1 &
    pid=$!
    printf '%s %s\n' "$pid" "$(start_ticks "$pid")" > "$pidfile"
fi

for _ in {1..120}; do
    if (exec 3<>/dev/tcp/127.0.0.1/8000) 2>/dev/null; then exit 0; fi
    if ! running; then tail -c 2048 "$log" >&2; exit 1; fi
    sleep .5
done
echo 'The development server has not opened port 8000 yet. Check Server logs.' >&2
exit 1
