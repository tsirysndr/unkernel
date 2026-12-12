#!/bin/bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# The sandbox user and shell on the bsdkrun VM roots (distro.Dockerfile):
# "user" with passwordless sudo, ble.sh loaded before the profile.d hooks of
# atuin and zoxide, and the README. Runs as root at build time.
# Usage: setup-user.sh NAME PKG, e.g. setup-user.sh Fedora "sudo dnf install"
set -euo pipefail
name=${1:?distribution name}
pkg=${2:?package install command}
here=$(cd "$(dirname "$0")" && pwd)

# ble.sh at the pin of guest/tools/install-blesh.sh, without its host helpers.
curl -fLsS --retry 3 -o "$here/ble.tar.xz" \
    https://github.com/akinomyoga/ble.sh/releases/download/v0.4.0-devel3/ble-0.4.0-devel3-2.tar.xz
# A plain comparison: busybox's sha256sum (NixOS) has no --quiet.
[ "$(sha256sum "$here/ble.tar.xz" | cut -d' ' -f1)" = bdcdcfff216495403adf82a701fe41675f64b64644dc77caabd3e015871ebd61 ] ||
    { echo "ble.sh checksum mismatch" >&2; exit 1; }
mkdir -p /usr/local/share/blesh /etc/profile.d
tar -xJf "$here/ble.tar.xz" --strip-components=1 -C /usr/local/share/blesh
cat > /etc/profile.d/00-unkernel-blesh.sh <<'SH'
# ble.sh line editing, attached at the end of ~/.bashrc. Loaded once: a
# second load (Fedora's bashrc sources profile.d twice) breaks its keymaps.
if [ -n "${BASH_VERSION-}" ] && [ -z "${BLE_VERSION-}" ]; then
    case $- in *i*) [ ! -r /usr/local/share/blesh/ble.sh ] || . /usr/local/share/blesh/ble.sh --attach=none ;; esac
fi
SH
# The guest images' profile files, with their once-per-shell guards.
if [ -d "$here/lib" ]; then
    install -m 755 "$here/lib/console-neofetch.sh" /etc/profile.d/unkernel-neofetch.sh
    install -m 755 "$here/lib/console-shell-tools.sh" /etc/profile.d/unkernel-shell-tools.sh
fi
install -m 755 "$here/sandbox-prompt.sh" /etc/profile.d/zz-unkernel-prompt.sh
# Slackware's /etc/profile sources only executable profile.d scripts.
chmod 755 /etc/profile.d/00-unkernel-blesh.sh

# The user, with the first free ID from 1000 (NixOS-WSL already has 1000).
if ! grep -q '^user:' /etc/passwd; then
    id=1000
    while awk -F: -v id="$id" '$3 == id { found = 1 } END { exit !found }' /etc/passwd /etc/group; do
        id=$((id + 1))
    done
    echo "user:x:$id:$id::/home/user:/bin/bash" >> /etc/passwd
    echo "user:x:$id:" >> /etc/group
    [ ! -f /etc/shadow ] || echo "user:*:20000:0:99999:7:::" >> /etc/shadow
    [ ! -f /etc/gshadow ] || echo "user:!::" >> /etc/gshadow
fi
mkdir -p /home/user
printf '%s\n' '[ ! -r ~/.bashrc ] || . ~/.bashrc' > /home/user/.bash_profile
# Non-login shells (Rex, Herdr, tmux) read the profile files from .bashrc;
# some distributions (Gentoo) set their prompt after profile.d, so the
# prompt comes last.
install -m 644 "$here/bashrc" /home/user/.bashrc
for file in .tmux.conf .tmux.conf.local; do
    [ ! -e "/usr/local/share/oh-my-tmux/$file" ] || ln -sfn "/usr/local/share/oh-my-tmux/$file" "/home/user/$file"
done
sed -e "s/@NAME@/$name/" -e "s/@PKG@/$pkg/" "$here/README" > /home/user/README
chown -R user:user /home/user
chmod 700 /home/user

# sudo without a password. NixOS links /etc/sudoers into the store and its
# sudo is not setuid outside the NixOS activation.
mkdir -p /etc/sudoers.d
echo 'user ALL=(ALL:ALL) NOPASSWD: ALL' > /etc/sudoers.d/kw-user
chmod 440 /etc/sudoers.d/kw-user
if [ -L /etc/sudoers ]; then cp --remove-destination "$(readlink -f /etc/sudoers)" /etc/sudoers; fi
grep -Eq '^[@#]includedir /etc/sudoers.d' /etc/sudoers || echo '@includedir /etc/sudoers.d' >> /etc/sudoers
chmod 440 /etc/sudoers
# NixOS's PAM account check for sudo runs the unix_chkpwd wrapper that only
# its activation creates; the account is ours, so permit it.
if [ -f /etc/pam.d/sudo ] && grep -q '^account .*/nix/store/.*pam_unix\.so' /etc/pam.d/sudo; then
    sed -i -E 's#^(account[[:space:]]+required[[:space:]]+)(/nix/store/[^[:space:]]+/)pam_unix\.so.*#\1\2pam_permit.so#' /etc/pam.d/sudo
fi
sudo=$(readlink -f "$(command -v sudo)")
chown root:root "$sudo"
chmod 4755 "$sudo"
su user -s /bin/bash -c 'sudo -n true' || { echo "sudo does not work for user" >&2; exit 1; }
