#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Build a console image from the distro's pinned ARM64 root filesystem.
set -euo pipefail
. "$KW_DISTRO_DIR/../../lib/env.sh"
. "$guest/lib/stage.sh"
: "${KW_EROFS_COMPRESS:=zstd,level=6}"
: "${KW_EROFS_OPTS:=-C131072 --workers=2}"
. "$guest/lib/image.sh"
. "$KW_DISTRO_DIR/pins.sh"
umask 022

archive_var="${KW_DISTRO^^}_TARBALL"
archive=${!archive_var:-"$dl/$KW_DISTRO-$ROOT_SHA256.tar.${ROOT_URL##*.}"}
if [[ -z ${!archive_var:-} ]]; then
	fetch_verified "$ROOT_URL" "$archive" "$ROOT_SHA256" ||
		fetch_verified "https://github.com/tsirysndr/unkernel-assets/releases/download/arm64-roots-20261205/$KW_DISTRO.tar.${ROOT_URL##*.}" "$archive" "$ROOT_SHA256"
fi
stage="$distro_out/$KW_DISTRO-root"
mkdir -p "$distro_out"
rm -rf "$stage"
mkdir "$stage"
# /dev is mounted by the base. These tarballs may contain real device nodes.
tar -xf "$archive" --exclude='./dev/*' --exclude='dev/*' --no-same-owner -C "$stage"
find "$stage" -type p -delete
chmod -R u+rwX "$stage"
mkdir -p "$stage"/{dev,proc,sys,run,tmp,data,usr/local/sbin,usr/lib}
echo "$KW_DISTRO" > "$stage/usr/lib/kw-distro"
rm -f "$stage/etc/inittab" "$stage/etc/resolv.conf" "$stage/etc/machine-id"
touch "$stage/etc/resolv.conf" "$stage/etc/machine-id"
rm -f "$stage"/etc/ssh/ssh_host_* "$stage/root/.ssh/authorized_keys"
sed -i 's/^root:[^:]*:/root:!:/' "$stage/etc/shadow"
install_tree "$guest/common/miniroot" "$stage"
# Arch Linux ARM ships a password-bearing alarm account at the console UID.
if [[ $KW_DISTRO == arch ]]; then
	for db in passwd shadow group gshadow; do
		sed -i '/^alarm:/d; s/\balarm\b/user/g' "$stage/etc/$db"
	done
	rm -rf "$stage/home/alarm"
fi
install_user "$stage" /bin/bash
# The package-install boot should finish before guest services are installed.
if [[ $KW_DISTRO == ubuntu ]]; then
    "$guest/tools/install-ubuntu-brew-deps.sh" "$stage"
fi
install_common "$stage"
chmod 755 "$stage"/etc/profile.d/kw-{neofetch,zz-shell-tools}.sh
if [[ $KW_DISTRO == fedora || $KW_DISTRO == ubuntu ]]; then
	"$guest/tools/install-docker.sh" "$stage"
fi
"$guest/tools/install-console-tools.sh" "$stage" linux /root /home/user /etc/skel
"$guest/tools/install-dev-tools.sh" "$stage" linux
"$guest/tools/install-rex.sh" "$stage" linux-arm64
if [[ $KW_DISTRO == ubuntu ]]; then
    "$guest/tools/install-homebrew.sh" "$stage"
    user_owner+=(--owner home/linuxbrew=1000:1000)
fi
distro_images "$KW_DISTRO" "$stage" "$archive" "$KW_DISTRO-${ROOT_SHA256:0:12}" --omit-special "${user_owner[@]}"
# These rolling-distribution root trees can be several GiB each.
rm -rf "$stage" "$distro_out/$KW_DISTRO.tar"
