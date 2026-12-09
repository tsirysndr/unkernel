#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
mkdir -p /run /var/log /etc/docker /root/.config/herder
mount -t tmpfs -o mode=0755 tmpfs /run
if [ -L /nix/var/nix/profiles/system ]; then
    ln -s /nix/var/nix/profiles/system /run/current-system
    export PATH=/usr/local/bin:/run/current-system/sw/bin:$PATH
fi
mount -t cgroup2 none /sys/fs/cgroup 2>/dev/null || :
# virtio-fs supplies the persistent root. Run Docker with VFS and no bridge,
# matching the Unkernel guest's storage and user-network constraints.
dockerd --storage-driver=vfs --iptables=false --ip6tables=false --bridge=none     --ip-forward=false --ip-masq=false >/var/log/dockerd.log 2>&1 &
if [ ! -e /root/.config/herder/daemon.toml ]; then
    printf '%s\n' 'listen = "127.0.0.1:7447"' > /root/.config/herder/daemon.toml
fi
herder daemon --config /root/.config/herder/daemon.toml >/var/log/herder.log 2>&1 &
herdr server >/var/log/herdr.log 2>&1 &
wait
