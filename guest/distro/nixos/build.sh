#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Reuse the activated NixOS system generation and its registered store.
# The kw initramfs supplies the kernel, PID 1 and console instead of WSL.
set -euo pipefail
. "$(dirname "$0")/../../lib/env.sh"
. "$guest/lib/stage.sh"
# Limit compression memory while packing the large Nix store tar stream.
: "${KW_EROFS_COMPRESS:=zstd,level=8}"
: "${KW_EROFS_OPTS:=-C131072 --workers=1}"
. "$guest/lib/image.sh"
. "$guest/distro/nixos/pins.sh"
umask 022

distro_unpack nixos NIXOS
# The upstream profile and shell wrappers assume WSL and an activated /run.
# Remove links before installing files so staging never follows guest paths.
rm -f "$stage/etc/profile" "$stage/bin/sh"
ln -s bash "$stage/bin/sh"
mkdir -p "$stage"/{data,tmp,sys,proc,run,root,home/user}
# Keep uid 1000 and its existing supplementary memberships for kwtty login.
sed -i 's/^nixos:/user:/; s|/home/nixos:|/home/user:|; /^\(root\|user\):/s|:[^:]*$|:/bin/bash|' "$stage/etc/passwd"
sed -i 's/^nixos:/user:/' "$stage/etc/shadow"
sed -i 's/\bnixos\b/user/g' "$stage/etc/group"
install_tree "$guest/distro/nixos/rootfs" "$stage"
# Use the same clean poweroff protocol as the other busybox-init guest.
for action in poweroff halt reboot; do
	ln -s /run/kw-lower/bin/busybox "$stage/bin/$action"
	strip_header "$guest/distro/alpine/rootfs/usr/local/sbin/$action" > "$stage/usr/local/sbin/$action"
	chmod 755 "$stage/usr/local/sbin/$action"
done
# kwtty also starts commands directly, using the conventional /usr/bin PATH.
generation=$(readlink "$stage/nix/var/nix/profiles/$(readlink "$stage/nix/var/nix/profiles/system")")
system_path=$(readlink "$stage$generation/sw")
for tool in "$stage$system_path"/bin/*; do
	name=${tool##*/}
	[ -L "$stage/usr/bin/$name" ] || [ -e "$stage/usr/bin/$name" ] ||
		ln -s "/nix/var/nix/profiles/system/sw/bin/$name" "$stage/usr/bin/$name"
done
ln -sfn /run/wrappers/bin/sudo "$stage/usr/bin/sudo"
# Use the same glibc as the system shell. The upstream /lib loader is a stub.
"$guest/tools/install-console-tools.sh" "$stage" linux /root /home/user /etc/skel
"$guest/tools/install-dev-tools.sh" "$stage" linux-nixos
"$guest/tools/install-rex.sh" "$stage" linux-arm64
shell=$(readlink "$stage/bin/bash")
loader=$(patchelf --print-interpreter "$stage$shell")
test -f "$stage$loader"
patchelf --set-interpreter "$loader" --set-rpath "${loader%/*}" "$stage/usr/local/libexec/rex-linux"
patchelf --set-interpreter "$loader" --set-rpath "${loader%/*}" "$stage/usr/local/bin/bun"
install_common "$stage" bash
chmod 700 "$stage/home/user"
distro_images nixos "$stage" "$NIXOS_TARBALL" "nixos-$NIXOS_VERSION" --owner home/user=1000:100
