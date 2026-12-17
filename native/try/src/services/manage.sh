#!/bin/bash
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive
action=$1 kind=$2 name=$3 port=$4
shift 4
install -d -m 700 /run/unkernel-services
exec 9>"/run/unkernel-services/$name.lock"
if ! flock -n 9; then
    echo 'Another service operation is in progress.'
    [ "$action" = status ] && exit 0
    exit 1
fi
# Daemons started by an init script must not inherit the lock descriptor.
# shellcheck disable=SC2016  # $1 belongs to the child bash.
probe='exec 3<>"/dev/tcp/127.0.0.1/$1"'
ready() { timeout 2 bash -c "$probe" bash "$port" 2>/dev/null; }
install_pkg() {
    dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null | grep -qx installed && return 0
    apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends "$1" && return 0
    apt-get -o DPkg::Lock::Timeout=120 update -qq &&
        apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends "$1"
}
if [ "$kind" = duckdb ]; then
    version=$1
    case "$version" in
        1.3.2) checksum=f322807f0f5d146d2bb1eea253f894d0a015561695408fa22981f085eb2b77ad ;;
        1.4.0) checksum=982993fc6173814beaf432d05ef20d8c5ed0f8a903b10938ed53cee2541bdc39 ;;
        *) echo 'Unknown DuckDB version' >&2; exit 1 ;;
    esac
    dest=/usr/local/bin/duckdb-$version
    if [ "$action" = install ] && [ ! -x "$dest" ]; then
        temp=$(mktemp -d /usr/local/bin/.duckdb-XXXXXXXX)
        trap 'rm -rf "$temp"' EXIT
        cd "$temp"
        curl -fsSL --retry 2 -o cli.zip "https://github.com/duckdb/duckdb/releases/download/v$version/duckdb_cli-linux-arm64.zip"
        echo "$checksum  cli.zip" | sha256sum -c -
        unzip -oq cli.zip duckdb
        chmod 755 duckdb
        mv duckdb "$dest"
    fi
    if [ -x "$dest" ]; then "$dest" --version; echo "$dest"; else echo 'Not installed'; fi
    exit
fi
if [ "$kind" = client ]; then
    if [ "$action" = status ]; then command -v "$name" || echo 'Not installed'; exit; fi
    if ! apt-cache show "$name" >/dev/null 2>&1; then apt-get update -qq; fi
    if apt-cache show "$name" >/dev/null 2>&1; then install_pkg "$name"; else
        install_pkg pipx
        PIPX_HOME=/opt/unkernel-service-clients PIPX_BIN_DIR=/usr/local/bin pipx install "$name"
    fi
    "$name" --version
    command -v "$name"
    exit
fi
if [ "$kind" = native ]; then
    pkg=$1
    case "$action" in
        start) install_pkg "$pkg" 9>&-; service "$name" start 9>&- ;;
        stop) if [ -x "/etc/init.d/$name" ]; then service "$name" stop; fi ;;
    esac
    if service "$name" status >/dev/null 2>&1; then
        if ready; then echo Running; else echo 'Started; waiting for listener'; fi
    else echo Stopped; fi
    exit
fi

# Inspect with the real CLI so opening the panel never starts a daemon.
if [ "$action" = status ] && { [ ! -S /run/docker.sock ] || [ ! -x /usr/bin/docker ]; }; then
    echo 'Docker offline'; exit
fi
cli=/usr/bin/docker
if [ "$action" = start ] && ! "$cli" version --format '{{.Server.Version}}' >/dev/null 2>&1; then
    # A stale socket can outlive dockerd. The image launcher returns as soon as
    # the socket exists, before the new daemon can always answer a request.
    docker info 9>&- >/dev/null 2>&1 || true
    for _ in {1..45}; do
        "$cli" version --format '{{.Server.Version}}' >/dev/null 2>&1 && break
        sleep 1
    done
    if ! "$cli" version --format '{{.Server.Version}}' >/dev/null; then
        tail -8 /var/log/docker.log >&2
        exit 1
    fi
fi
state() {
    "$cli" container ls -a --filter "name=^/${name}$" --format '{{.State}}'
}
current=$(state)
if [ -n "$current" ]; then
    owner=$("$cli" inspect -f '{{ index .Config.Labels "dev.unkernel.try.service" }}' "$name")
    [ "$owner" = "$name" ] || { echo 'An unrelated container has this name.' >&2; exit 1; }
fi
case "$action" in
    start)
        if [ -z "$current" ]; then
            "$cli" create --name "$name" --label "dev.unkernel.try.service=$name" \
                --network bridge --publish "127.0.0.1:$port:$port" "$@" >/dev/null
        fi
        if [ "$current" != running ]; then "$cli" start "$name" >/dev/null; fi ;;
    stop) if [ "$current" = running ]; then "$cli" stop "$name" >/dev/null; fi ;;
    logs) if [ -n "$current" ]; then "$cli" logs --tail 30 "$name" 2>&1; else echo 'No container yet.'; fi; exit ;;
esac
case "$(state)" in
    running)
        pid=$("$cli" inspect -f '{{.State.Pid}}' "$name")
        if nsenter -t "$pid" -n timeout 2 bash -c "$probe" bash "$port" 2>/dev/null && ready; then
            echo Running
        else echo 'Started; waiting for listener'; fi ;;
    exited) echo "Stopped (exit $("$cli" inspect -f '{{.State.ExitCode}}' "$name"))" ;;
    '') echo 'Not created' ;;
    *) state ;;
esac
