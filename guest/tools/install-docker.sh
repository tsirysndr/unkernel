#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Alpine, Fedora and Ubuntu guest images use BusyBox init. Debian installs its own SysV packages.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?image root required}
archive=$vendor/downloads/docker-arm64-28.5.2.tgz
fetch_verified https://download.docker.com/linux/static/stable/aarch64/docker-28.5.2.tgz "$archive" \
    9e4f82996ab790724094475ebed33a736434bfe5d45231b676fef22ffb80044d
mkdir -p "$dest"/{etc/docker,usr/local/bin,usr/local/libexec,usr/bin}
tar -xz --strip-components=1 -C "$dest/usr/local/bin" -f "$archive"
crun=$vendor/downloads/crun-1.31-linux-arm64-disable-systemd
fetch_verified "https://github.com/containers/crun/releases/download/1.31/${crun##*/}" "$crun" \
    2fd023c8a110edd31a2eb2617a3d7633d2615364938250c89cb13fffd9f0ed38
install -m 755 "$crun" "$dest/usr/bin/crun"
install -m 755 "$root/guest/distro/debian/rootfs/usr/local/libexec/kw-docker-runtime" "$dest/usr/local/libexec/"
# The guest root is itself an overlay. VFS also works with a RAM-backed
# upperdir. These images ship without iptables, so use host or none networking.
cat > "$dest/etc/docker/daemon.json" <<'JSON'
{
  "storage-driver": "vfs",
  "bridge": "none",
  "iptables": false,
  "ip6tables": false,
  "ip-forward": false,
  "ip-masq": false,
  "default-cgroupns-mode": "host",
  "exec-opts": ["native.cgroupdriver=cgroupfs"],
  "default-runtime": "kw-crun",
  "runtimes": { "kw-crun": { "path": "/usr/local/libexec/kw-docker-runtime" } }
}
JSON
# BusyBox init runs once actions after sysinit and leaves the console available.
# The console user's private group owns the socket. Minimal Alpine builds
# can have only a root account.
group=root
if grep -q '^user:' "$dest/etc/group"; then group=user; fi
daemon_path=/usr/local/bin:/usr/local/sbin:/usr/sbin:/usr/bin:/sbin:/bin
entry="::once:/run/kw-lower/bin/busybox env PATH=$daemon_path /usr/local/bin/dockerd --group=$group >>/var/log/docker.log 2>&1"
grep -Fxq "$entry" "$dest/etc/inittab" || echo "$entry" >> "$dest/etc/inittab"
