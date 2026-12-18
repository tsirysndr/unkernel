#!/bin/bash
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive
action=$1 kind=$2 name=$3 port=$4
shift 4
apply_url=false
if [[ $action == apply-prisma-url ]]; then
    apply_url=true
    action=start
fi
install -d -m 700 /run/unkernel-services
lock=$name
if [[ $kind == studio ]]; then lock=studio-port-$port; fi
[ "$kind" != clients ] || lock=database-clients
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
apt_install() {
    apt-get -o DPkg::Lock::Timeout=120 -o Acquire::Retries=2 -o Acquire::Languages=none update --error-on=any &&
        apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends "$@"
}
install_pkg() {
    dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null | grep -qx installed && return 0
    apt_install "$1"
}
# STUDIO_MANAGER_SOURCE
if [ "$kind" = clients ]; then
    for client in pgcli litecli mycli duckdb; do printf '%s: ' "$client"; "$client" --version; done
    exit
fi
if [ "$kind" = duckdb-server ]; then
    [ "$1" = 2.0.1 ] || exit 2
    cli=/usr/local/bin/duckdb-2.0.1
    pidfile=/run/unkernel-services/duckdb.pid
    input=/run/unkernel-services/duckdb.stdin
    logfile=/run/unkernel-services/duckdb.log
    home=$(getent passwd user | cut -d: -f6)
    [ -n "$home" ]
    daemon=(start-stop-daemon --pidfile "$pidfile" --name duckdb-2.0.1 --user user)
    running() { "${daemon[@]}" --status; }
    if [[ $action == stop || $action == restart ]] && running; then
        printf '.quit\n' 1<>"$input"
        for _ in {1..20}; do running || break; sleep 1; done
        if running; then "${daemon[@]}" --stop --retry TERM/20; fi
    fi
    case "$action" in
        start|restart)
            if ! running; then
                extdir=$home/.duckdb/extensions/v2.0.1/linux_arm64
                runuser -u user -- mkdir -p "$extdir"
                for ext in quack httpfs; do
                    if ! runuser -u user -- test -e "$extdir/$ext.duckdb_extension"; then
                        runuser -u user -- ln -s "/usr/local/share/duckdb/extensions/v2.0.1/linux_arm64/$ext.duckdb_extension" "$extdir/"
                    fi
                done
                # The CLI serves until stdin reaches EOF. Its own read/write FIFO
                # keeps stdin open even after the service manager disconnects.
                [ -p "$input" ] || mkfifo -m 600 "$input"
                echo "Starting DuckDB on localhost:$port"
                HOME="$home" "${daemon[@]}" --start --startas "$cli" --chuid user --chdir "$home" --background --make-pidfile --no-close \
                    -- "$home/service.duckdb" -cmd "FROM quack_serve('quack:127.0.0.1', create_secret_if_not_exists=true) SELECT listen_url;" <>"$input" 9>&- >"$logfile" 2>&1
                for attempt in {1..90}; do
                    if running; then ready && break
                    elif (( attempt > 5 )); then break; fi
                    sleep 1
                done
                if ! running || ! ready; then tail -15 "$logfile" >&2; exit 1; fi
            fi ;;
        logs) if [ -f "$logfile" ]; then tail -30 "$logfile"; fi; exit ;;
    esac
    if running; then
        if ready; then echo Running; else echo 'Started; waiting for listener'; fi
    else echo Stopped; fi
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
            fi
            install_pkg "postgresql-$major" 9>&-
        fi
        if [ ! -f "/etc/postgresql/$major/main/postgresql.conf" ]; then pg_createcluster "$major" main; fi
        pg_ctlcluster "$major" main status >/dev/null 2>&1 || pg_ctlcluster "$major" main start 9>&-
    elif [ "$action" = restart ]; then
        pg_ctlcluster "$major" main restart 9>&-
    elif [ "$action" = logs ]; then
        tail -30 "/var/log/postgresql/postgresql-$major-main.log"
        exit
    elif [ "$action" = stop ] && pg_ctlcluster "$major" main status >/dev/null 2>&1; then
        pg_ctlcluster "$major" main stop
    fi
    if pg_ctlcluster "$major" main status >/dev/null 2>&1; then
        if pg_isready -qh 127.0.0.1 -p "$port"; then echo Running; else echo 'Started; waiting for listener'; fi
    else echo Stopped; fi
    exit
fi
if [ "$kind" = native ]; then
    pkg=$1
    case "$action" in
        start) install_pkg "$pkg" 9>&-; service "$name" start 9>&- ;;
        restart) service "$name" restart 9>&- ;;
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
    if ! flock -n 8; then
        echo "Waiting for the Docker startup lock…"
        flock -w 240 8
    fi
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
        nsenter -t "$pid" -n timeout 2 bash -c "$probe" bash "$port" 2>/dev/null && ready || return 1
    if [[ $name == try-k3s-* ]]; then
        "$cli" exec "$name" k3s kubectl --request-timeout=3s get --raw=/readyz 2>/dev/null | grep -qx ok || return 1
    fi
    if [[ $name == try-garage-* ]]; then
        "$cli" exec "$name" /garage bucket info sandbox >/dev/null 2>&1 || return 1
    fi
}
current=$(state)
if [ -n "$current" ]; then
    owner=$("$cli" inspect -f '{{ index .Config.Labels "dev.unkernel.try.service" }}' "$name")
    [ "$owner" = "$name" ] || { echo 'An unrelated container has this name.' >&2; exit 1; }
    if [[ $name == try-drizzle-gateway-* && $current == exited && ( $action == start || $action == restart ) ]] &&
       [[ $("$cli" inspect -f '{{ index .Config.Labels "dev.unkernel.try.drizzle-ipv4" }}' "$name") != 1 ]]; then
        # Keep the named connection volume and existing password when repairing an old listener.
        "$cli" rm "$name" >/dev/null
        action=start
        current=
    fi
fi
if [[ $name == try-drizzle-gateway-* && ( $action == start || $action == restart ) ]]; then
    dir=/var/lib/unkernel-services/drizzle
    install -d -m 755 "$dir"
    # Older containers bind-mount this file. Keep the inode when updating it.
    (
        flock 8
        tmp=$(mktemp "$dir/preload.XXXXXX")
        trap 'rm -f "$tmp"' EXIT
        cat >"$tmp" <<'JS'
# DRIZZLE_PRELOAD_SOURCE
JS
        if ! cmp -s "$tmp" "$dir/ipv4.cjs"; then cat "$tmp" >"$dir/ipv4.cjs"; fi
    ) 8>"$dir/preload.lock"
    if [[ $current == running && $action == start ]] &&
       [[ $(curl -sI --max-time 3 -o /dev/null -w '%{http_code}' http://127.0.0.1:4983/unkernel-drizzle-bootstrap) != 204 ]]; then
        action=restart
    fi
fi
case "$action" in
    start)
        if [ -z "$current" ]; then
            image=$1
            shift
            network=(--network bridge --publish "127.0.0.1:$port:$port")
            options=()
            while [ "${1:-}" = --env ]; do options+=("$1" "$2"); shift 2; done
            while [[ ${1:-} == --extra-port ]]; do
                [[ $2 =~ ^[1-9][0-9]{0,4}$ && $2 -le 65535 ]] || exit 2
                network+=(--publish "127.0.0.1:$2:$2")
                shift 2
            done
            case "$image" in
                rancher/k3s:*)
                    # Docker runs inside the dedicated guest kernel.
                    hierarchy=/sys/fs/cgroup
                    controllers=$(cat "$hierarchy/cgroup.controllers")
                    if [[ " $controllers " == *" cpu "* && " $controllers " == *" memory "* ]]; then
                        options+=(--privileged --cgroupns=host)
                        for parent in "$hierarchy" "$hierarchy/docker"; do
                            [[ ! -d $parent ]] || echo '+cpu +memory +pids' >"$parent/cgroup.subtree_control"
                        done
                    else
                        echo "This kernel lacks the CPU or memory cgroup controller. Starting the Kubernetes API without a local agent."
                        set -- "$@" --disable-agent
                    fi
                    options+=(--tmpfs /run --tmpfs /var/run
                              --mount "type=volume,src=$name-data,dst=/var/lib/rancher/k3s") ;;
                prisma:7.10.1)
                    image=node:24-bookworm-slim
                    # Studio validates browser origins and listens on loopback.
                    # Sharing the guest network preserves both properties.
                    network=(--network host)
                    project=/home/user/.config/prisma-studio
                    runuser -u user -- mkdir -p -m 700 "$project"
                    if ! runuser -u user -- test -e "$project/url"; then
                        # shellcheck disable=SC2016 # The guest shell expands its argument.
                        runuser -u user -- sh -c 'umask 077; printf "%s\n" file:///studio/sandbox.db >"$1/url"' sh "$project"
                    fi
                    options+=(--user "$(id -u user):$(id -g user)" --workdir /studio
                              --env HOME=/studio --env PRISMA_HIDE_UPDATE_MESSAGE=1
                              --mount "type=bind,src=$project,dst=/studio")
                    # shellcheck disable=SC2016 # This program runs in the container.
                    set -- sh -ec '
                        if [ ! -x /studio/tools/node_modules/.bin/prisma ]; then
                            echo "Installing Prisma Studio…"
                            npm install --loglevel=http --prefix /studio/install --ignore-scripts --no-audit --no-fund prisma@7.10.1
                            mv /studio/install /studio/tools
                        fi
                        cd /tmp
                        echo "module.exports={datasource:{url:process.env.DATABASE_URL}}" >studio.config.cjs
                        export DATABASE_URL
                        DATABASE_URL=$(cat /studio/url)
                        exec /studio/tools/node_modules/.bin/prisma studio --browser none --port 5555 --config /tmp/studio.config.cjs
                    ' ;;
                ghcr.io/drizzle-team/gateway:*)
                    # The upstream server requests :: on a guest with IPv4 sockets.
                    # Bind only guest loopback and allow databases in this same
                    # sandbox to be reached by their usual localhost addresses.
                    dir=/var/lib/unkernel-services/drizzle
                    network=(--network host)
                    options+=(--entrypoint bun --label dev.unkernel.try.drizzle-ipv4=1
                              --mount "type=bind,src=$dir/ipv4.cjs,dst=/entry/ipv4.cjs,readonly")
                    set -- --preload /entry/ipv4.cjs /entry/index.js
                    pass=/etc/drizzle-gateway.pass
                    if [ ! -s "$pass" ]; then
                        (umask 077; openssl rand -hex 24 >"$pass.new")
                        chgrp "$(id -gn user)" "$pass.new"
                        chmod 640 "$pass.new"
                        mv "$pass.new" "$pass"
                    fi
                    export MASTERPASS
                    MASTERPASS=$(cat "$pass")
                    options+=(--env PORT=4983 --env MASTERPASS
                              --mount "type=volume,src=$name-data,dst=/app") ;;
            esac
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
            if [[ $image == dxflrs/garage:* ]]; then
                dir="/var/lib/unkernel-services/$name"
                configure_garage "$dir" /etc/garage-s3.env "$(id -gn user)"
                options+=(--mount "type=bind,src=$dir/garage.toml,dst=/etc/garage.toml,readonly"
                          --mount "type=volume,src=$name-storage,dst=/var/lib/garage"
                          --env-file "$dir/container.env")
            fi
            "$cli" create --name "$name" --label "dev.unkernel.try.service=$name" \
                "${network[@]}" "${options[@]}" "$image" "$@" >/dev/null
        fi
        if [[ $apply_url == true && $current == running ]]; then
            "$cli" restart "$name" >/dev/null
        elif [ "$current" != running ]; then
            echo "Starting $name"
            "$cli" start "$name" >/dev/null
            "$cli" logs --follow --tail 20 "$name" 2>&1 &
            follower=$!
            trap 'kill "$follower" 2>/dev/null || true' EXIT
            attempts=60
            [[ $name != try-prisma-studio-* && $name != try-drizzle-gateway-* ]] || attempts=600
            for ((i=0; i<attempts; i++)); do
                container_ready && break
                kill -0 "$follower" 2>/dev/null || break
                sleep 1
            done
            kill "$follower" 2>/dev/null || true
            wait "$follower" 2>/dev/null || true
            trap - EXIT
        fi ;;
    restart)
        "$cli" restart "$name" >/dev/null
        if [[ $name == try-drizzle-gateway-* ]]; then
            for _ in {1..30}; do
                container_ready && break
                sleep 1
            done
        fi ;;
    stop) if [ "$current" = running ]; then "$cli" stop "$name" >/dev/null; fi ;;
    logs) if [ -n "$current" ]; then "$cli" logs --tail 30 "$name" 2>&1; else echo 'No container yet.'; fi; exit ;;
esac
case "$(state)" in
    running)
        if container_ready; then
            echo Running
        else echo 'Started; waiting for listener'; fi ;;
    exited)
        echo "Stopped (exit $("$cli" inspect -f '{{.State.ExitCode}}' "$name"))"
        if [[ $action == start || $action == restart ]]; then
            "$cli" logs --tail 20 "$name" >&2
            exit 1
        fi ;;
    '') echo 'Not created' ;;
    *) state ;;
esac
