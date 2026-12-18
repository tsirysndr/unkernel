# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
# Called by manage.sh under its per-service lock.
if [[ $kind == studio ]]; then
    tools=/opt/unkernel-studios
    run=/run/unkernel-services
    pidfile=$run/$name.pid
    log=$run/$name.log
    case "$name" in
        try-prisma-studio-7.10.1)
            exe=$tools/bin/node
            project=/home/user/.config/prisma-studio
            workdir=$project
            args=("$tools/prisma/node_modules/prisma/build/index.js" studio --browser none --port 5555 --config "$tools/studio.config.cjs")
            ;;
        try-drizzle-gateway-1.7.0|try-drizzle-gateway-1.8.0)
            exe=$tools/bin/bun
            project=/home/user/.local/share/$name
            workdir=$tools/gateway-${name##*-}
            args=(--preload "$tools/drizzle-preload.cjs" "$tools/gateway-${name##*-}/index.js")
            ;;
        *) exit 2 ;;
    esac
    # Root in a sandbox may lack permission to follow another UID's /proc/PID/exe.
    # Match the kernel start tick as well as the PID, excluding exited zombies.
    birth() {
        local pid
        read -r pid <"$pidfile" && [[ $pid =~ ^[0-9]+$ ]] &&
            awk '$3 != "Z" {print $22}' "/proc/$pid/stat"
    }
    alive() {
        local tick
        [[ -s $pidfile.birth ]] && tick=$(birth 2>/dev/null) && [[ -n $tick && $tick == "$(<"$pidfile.birth")" ]]
    }
    if [[ $action == logs ]]; then
        if [[ -f $log ]]; then tail -30 "$log"; else echo 'No logs yet.'; fi
        exit
    fi
    if [[ $action == restart || $action == stop || $apply_url == true ]]; then
        if alive; then
            kill -TERM "$(<"$pidfile")"
            for _ in {1..20}; do alive || break; sleep 1; done
            if alive; then echo "Studio did not stop within 20 seconds." >&2; exit 1; fi
        fi
    fi
    if [[ $action == start || $action == restart ]]; then
        if [[ $exe == */bun ]]; then
            runuser -u user -- mkdir -p -m 700 "$project"
            # Gateway checks for this exact path in /proc/mounts. Expose the
            # existing store in place only when its overlay is on the data disk.
            if grep -qx 'upper=data' /run/kw-base && ! mountpoint -q "$project"; then
                (
                    cd -P -- "$project"
                    [[ $PWD == "$project" ]] || { echo "Unexpected Gateway store path." >&2; exit 1; }
                    if [[ $(findmnt -n -o TARGET -T .) == / ]]; then
                        mount --no-canonicalize --bind . .
                    fi
                )
            fi
        fi
        if ! alive; then
            if ready; then echo "Port $port is already in use." >&2; exit 1; fi
            if [[ $exe == */node ]]; then
                runuser -u user -- mkdir -p -m 700 "$project"
                runuser -u user -- bash -ec 'cd "$1"; if [[ ! -f url ]]; then umask 077; echo file:///studio/sandbox.db >url; fi' bash "$project"
                DATABASE_URL=$(runuser -u user -- cat "$project/url")
                [[ $DATABASE_URL != file:///studio/sandbox.db ]] || DATABASE_URL="file://$project/sandbox.db"
                export DATABASE_URL PRISMA_HIDE_UPDATE_MESSAGE=1
            else
                pass=/etc/drizzle-gateway.pass
                if [[ ! -s $pass ]]; then
                    (umask 077; openssl rand -hex 24 >"$pass.new")
                    chgrp "$(id -gn user)" "$pass.new"
                    chmod 640 "$pass.new"
                    mv "$pass.new" "$pass"
                fi
                MASTERPASS=$(cat "$pass")
                export MASTERPASS PORT=4983 STORE_PATH="$project"
            fi
            export HOME=/home/user
            echo "Starting the preinstalled $name…"
            # Log and PID files stay under a root-owned directory.
            (umask 077; touch "$log")
            rm -f "$pidfile" "$pidfile.birth"
            start-stop-daemon --exec "$exe" --pidfile "$pidfile" --start --chuid user --chdir "$workdir" --background --make-pidfile --no-close -- "${args[@]}" </dev/null >>"$log" 2>&1 9>&-
            for _ in {1..50}; do
                if [[ -s $pidfile ]] && birth >"$pidfile.birth" && [[ -s $pidfile.birth ]]; then break; fi
                sleep 0.1
            done
            for i in {1..120}; do
                alive && ready && break
                if ((i > 2)) && ! alive; then tail -20 "$log" >&2; exit 1; fi
                sleep 1
            done
        fi
    fi
    if alive; then
        if ready; then echo Running; else echo 'Started; waiting for listener'; fi
    else echo Stopped; fi
    exit
fi
