#!/bin/bash
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive
action=$1 kind=$2 name=$3 port=$4
shift 4
install -d -m 700 /run/unkernel-services
lock=$name
case "$kind" in client|clients|duckdb) lock=database-clients ;; esac
exec 9>"/run/unkernel-services/$lock.lock"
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
duckdb_client() (
    local version=$1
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
)
if [ "$kind" = duckdb ]; then duckdb_client "$1"; exit; fi
if [ "$kind" = clients ]; then
    version=$1
    shift
    if [ "$action" = install ]; then
        missing=()
        for client in "$@"; do
            command -v "$client" >/dev/null || missing+=("$client")
        done
        if (( ${#missing[@]} )); then
            apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends "${missing[@]}" ||
                { apt-get update -qq && apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends "${missing[@]}"; }
        fi
        duckdb_client "$version"
        if ! command -v duckdb >/dev/null; then ln -s "duckdb-$version" /usr/local/bin/duckdb; fi
    fi
    for client in "$@" duckdb; do
        if command -v "$client" >/dev/null; then printf '%s: ' "$client"; "$client" --version; else echo "$client: not installed"; fi
    done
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
if [ "$kind" = postgres-package ]; then
    major=$1
    case "$major" in 17|18|19) ;; *) exit 2 ;; esac
    if [ "$action" = start ]; then
        if [ ! -x "/usr/lib/postgresql/$major/bin/postgres" ]; then
            if [ "$major" != 17 ]; then
                key=/etc/apt/keyrings/unkernel-postgresql.asc
                install -d -m 755 /etc/apt/keyrings
                temp=$(mktemp -d)
                trap 'rm -rf "$temp"' EXIT
                curl -fsSL --retry 3 --retry-all-errors https://www.postgresql.org/media/keys/ACCC4CF8.asc -o "$temp/key"
                echo "0144068502a1eddd2a0280ede10ef607d1ec592ce819940991203941564e8e76  $temp/key" | sha256sum -c -
                install -m 644 "$temp/key" "$key"
                echo "deb [arch=arm64 signed-by=$key] https://apt.postgresql.org/pub/repos/apt trixie-pgdg main" > /etc/apt/sources.list.d/unkernel-postgresql.list
                apt-get -o Acquire::Languages=none update
            fi
            install_pkg "postgresql-$major" 9>&-
        fi
        if [ ! -f "/etc/postgresql/$major/main/postgresql.conf" ]; then pg_createcluster "$major" main; fi
        pg_ctlcluster "$major" main status >/dev/null 2>&1 || pg_ctlcluster "$major" main start 9>&-
    elif [ "$action" = logs ]; then
        tail -30 "/var/log/postgresql/postgresql-$major-main.log"
        exit
    elif [ "$action" = stop ] && pg_ctlcluster "$major" main status >/dev/null 2>&1; then
        pg_ctlcluster "$major" main stop
    fi
    if pg_ctlcluster "$major" main status >/dev/null 2>&1 && pg_isready -qh 127.0.0.1 -p "$port"; then echo Running; else echo Stopped; fi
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
if [ "$action" = start ]; then echo "Checking the Debian Docker daemon…"; fi
daemon_ready() {
    [ -S /var/run/docker.sock ] && curl -fsS --max-time 3 --noproxy '*' --unix-socket /var/run/docker.sock http://localhost/_ping 2>/dev/null | grep -qx OK
}
start_docker() (
    exec 8>/run/unkernel-services/docker.lock
    flock -w 240 8
    daemon_ready && return 0
    if [ ! -x "$cli" ] || [ ! -f /etc/docker/daemon.json ]; then
        docker info 8>&- 9>&- >/dev/null || true
        daemon_ready && return 0
    fi

    # Loading containerd from a cold browser disk can exceed dockerd's own
    # startup deadline. Bring it up first and pass its ready socket to dockerd.
    echo "Starting containerd in Debian…"
    socket=/run/containerd/containerd.sock
    if [ ! -S "$socket" ]; then
        setsid containerd </dev/null 8>&- 9>&- >>/var/log/unkernel-containerd.log 2>&1 &
    fi
    for _ in {1..120}; do
        daemon_ready && return 0
        if [ -S "$socket" ] && timeout 5 ctr --address "$socket" version >/dev/null 2>&1; then break; fi
        sleep 1
    done
    if ! timeout 5 ctr --address "$socket" version >/dev/null 2>&1; then
        tail -10 /var/log/unkernel-containerd.log >&2 || true
        echo 'containerd did not become ready.' >&2
        return 1
    fi
    echo "Starting Docker in Debian…"
    for attempt in {1..90}; do
        daemon_ready && return 0
        if (( attempt == 1 || attempt % 15 == 0 )); then
            if ! pgrep -x dockerd >/dev/null; then
                setsid dockerd --containerd="$socket" </dev/null 8>&- 9>&- >>/var/log/docker.log 2>&1 &
            fi
        fi
        sleep 1
    done
    tail -10 /var/log/docker.log >&2
    return 1
)
if [ "$action" = start ]; then
    start_docker
    "$cli" info --format 'Docker storage: {{.Driver}} at {{.DockerRootDir}}'
fi
state() {
    "$cli" container ls -a --filter "name=^/${name}$" --format '{{.State}}'
}
container_ready() {
    local pid
    pid=$("$cli" inspect -f '{{.State.Pid}}' "$name") &&
        nsenter -t "$pid" -n timeout 2 bash -c "$probe" bash "$port" 2>/dev/null && ready
}
current=$(state)
if [ -n "$current" ]; then
    owner=$("$cli" inspect -f '{{ index .Config.Labels "dev.unkernel.try.service" }}' "$name")
    [ "$owner" = "$name" ] || { echo 'An unrelated container has this name.' >&2; exit 1; }
fi
case "$action" in
    start)
        if [ -z "$current" ]; then
            image=$1
            shift
            options=()
            while [ "${1:-}" = --env ]; do options+=("$1" "$2"); shift 2; done
            if ! "$cli" image inspect "$image" >/dev/null 2>&1; then
                case "$image" in
                    postgres:16-alpine) digest=0c39272ad29a6727398a3544a91ccdcc54752fd9224c56c9554638a8c02b8fac ;;
                    postgres:17-alpine) digest=9124959a4a853dcfc415b43f7f57ba1b40cb44358498014d61bcc5dfc44e0767 ;;
                    postgres:18-alpine) digest=b9b4c4309aca6f72bd8a820ebfd61a03fe45a1362d54c79e79aa11145ecf1fd1 ;;
                    postgres:19-alpine) digest=0a6a3fe9e27c605e85f49b658b856f706475584e952a82c9bed449220966b537 ;;
                    *) digest= ;;
                esac
                sources=("$image" "$image" "$image")
                if [ -n "$digest" ]; then
                    sources=("mirror.gcr.io/library/postgres@sha256:$digest" "postgres@sha256:$digest" "public.ecr.aws/docker/library/postgres@sha256:$digest")
                fi
                pulled=
                pull_log=/run/unkernel-services/$name.pull.log
                set -o pipefail
                for source in "${sources[@]}"; do
                    echo "Fetching $image from $source"
                    if "$cli" image inspect "$source" >/dev/null 2>&1 || "$cli" pull "$source" 2>&1 | tee "$pull_log"; then
                        pulled=$source
                        break
                    fi
                    if grep -Eiq 'read-only file system|input/output error|no space left on device|disk quota exceeded' "$pull_log"; then
                        df -h /data >&2
                        df -i /data >&2
                        dmesg | tail -10 >&2
                        echo "The sandbox disk rejected a write. Image download retries stopped." >&2
                        exit 1
                    fi
                    sleep 2
                done
                [ -n "$pulled" ] || { echo "Could not download $image after three attempts. Start again to retry." >&2; exit 1; }
                image=$pulled
            fi
            "$cli" create --name "$name" --label "dev.unkernel.try.service=$name" \
                --network bridge --publish "127.0.0.1:$port:$port" "${options[@]}" "$image" "$@" >/dev/null
        fi
        if [ "$current" != running ]; then
            echo "Starting $name"
            "$cli" start "$name" >/dev/null
            "$cli" logs --follow --tail 20 "$name" 2>&1 &
            follower=$!
            trap 'kill "$follower" 2>/dev/null || true' EXIT
            for _ in {1..60}; do
                container_ready && break
                kill -0 "$follower" 2>/dev/null || break
                sleep 1
            done
            kill "$follower" 2>/dev/null || true
            wait "$follower" 2>/dev/null || true
            trap - EXIT
        fi ;;
    stop) if [ "$current" = running ]; then "$cli" stop "$name" >/dev/null; fi ;;
    logs) if [ -n "$current" ]; then "$cli" logs --tail 30 "$name" 2>&1; else echo 'No container yet.'; fi; exit ;;
esac
case "$(state)" in
    running)
        if container_ready; then
            echo Running
        else echo 'Started; waiting for listener'; fi ;;
    exited) echo "Stopped (exit $("$cli" inspect -f '{{.State.ExitCode}}' "$name"))" ;;
    '') echo 'Not created' ;;
    *) state ;;
esac
