#!/bin/bash
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
# Select ext4 before the first pull. Switching graph drivers on a populated
# Docker store would hide its containers, images and volumes.
set -eu
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
grep -qx 'name=debian' /run/kw-base || exit 0
grep -qx 'upper=data' /run/kw-base || exit 0
[ "$(findmnt -n -o FSTYPE -M /data)" = ext4 ] || exit 0
case ",$(findmnt -n -o OPTIONS -M /data)," in *,ro,*) echo '/data is read-only; Docker storage cannot be initialized.' >&2; exit 1 ;; esac
conf=/etc/docker/daemon.json
[ -f "$conf" ] || exit 0
grep -Eq '"(data-root|storage-driver)"[[:space:]]*:' "$conf" && exit 0
install -d -m 700 /run/unkernel-services
exec 8>/run/unkernel-services/docker.lock
flock -w 120 8
grep -Eq '"(data-root|storage-driver)"[[:space:]]*:' "$conf" && exit 0
shopt -s nullglob
objects=(/var/lib/docker/containers/* /var/lib/docker/volumes/*/_data /var/lib/docker/image/*/imagedb/content/sha256/* /var/lib/docker/plugins/*/config.json )
if (( ${#objects[@]} )) || [ -d /var/lib/docker/swarm/raft ]; then echo 'Keeping the existing Docker data store.'; exit 0; fi
root=/data/distros/debian/docker
install -d -m 710 "$root"
temp=$(mktemp /etc/docker/.try-storage.XXXXXX)
trap 'rm -f "$temp"' EXIT
# Minimal images have awk but may not have Python or jq. Let dockerd
# validate the complete JSON document before atomically replacing it.
awk -v root="$root" '
    { document = document $0 "\n" }
    END {
        if (!sub(/}[[:space:]]*$/, "", document)) exit 1
        separator = document ~ /^[[:space:]]*[{][[:space:]]*$/ ? "" : ","
        printf "%s%s\n  \"data-root\": \"%s\",\n  \"storage-driver\": \"overlay2\"\n}\n", document, separator, root
    }
' "$conf" > "$temp"
dockerd --validate --config-file="$temp" >/dev/null
chmod --reference="$conf" "$temp"
mv "$temp" "$conf"
if pgrep -x dockerd >/dev/null; then
    service docker stop 8>&-
    setsid service docker start </dev/null 8>&- >>/var/log/kw-docker.log 2>&1 &
fi
echo "Configured overlay2 on $root"
