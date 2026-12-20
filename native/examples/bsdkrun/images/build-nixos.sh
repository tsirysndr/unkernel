#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Adapt the amd64 upstream NixOS root to the bsdkrun console and native network.
set -euo pipefail
output=$(realpath -m "${1:?pass the prepared roots directory}")
archive=$(realpath "${2:?pass the 2605.7.2 amd64 NixOS-WSL archive}")
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../../.." && pwd)
test ! -e "$output/nixos-vm"
test -x "$output/alpine-vm/usr/local/bin/rex"
test -x "$output/debian-vm/usr/local/bin/rex"
printf '%s  %s\n' e7180ad555fdcb8e1e057e2ef056de467603a5e502ff8531053738371be3f6b9 "$archive" | sha256sum -c -
stage=$(mktemp -d "$output/.nixos-vm.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
tar xzf "$archive" -C "$stage" --no-same-owner --exclude='./dev/*'

# Copy closures into the guest's own Nix store and register them in its database.
export NIX_CONFIG=$'experimental-features = nix-command flakes\n'
ref=github:NixOS/nixpkgs/3c1b4aef12b6d7161428c0a4caf721a9ebc69277
packages=(busybox bash sudo tmux git tig perl btop htop iputils net-tools iproute2
    procps ripgrep fzf less util-linux curl wget vim file zstd xz unzip docker
    containerd runc iptables)
installables=()
for package in "${packages[@]}"; do installables+=("$ref#$package"); done
closures=$(nix build --no-link --print-out-paths "${installables[@]}")
mapfile -t paths <<<"$closures"
nix copy --to "local?root=$stage" "${paths[@]}"

mkdir -p "$stage"/{bin,usr/bin,usr/local/bin,usr/local/libexec,usr/local/share,etc/profile.d,etc/ssl/certs,tmp,run,proc,sys,dev}
# Start the bsdkrun early init without depending on the WSL activation script.
busybox=
for path in "${paths[@]}"; do
    if [[ -x "$path/bin/busybox" ]]; then busybox="$path/bin/busybox"; fi
    for tool in "$path"/bin/*; do
        [[ -x $tool && ! -d $tool ]] || continue
        name=${tool##*/}
        [[ -e "$stage/usr/local/bin/$name" || -L "$stage/usr/local/bin/$name" ]] ||
            ln -s "$tool" "$stage/usr/local/bin/$name"
    done
done
test -n "$busybox"
while IFS= read -r applet; do
    [[ "$applet" =~ ^[a-zA-Z0-9_+.-]+$ ]] || continue
    [[ -e "$stage/usr/bin/$applet" || -L "$stage/usr/bin/$applet" ]] ||
        ln -s "$busybox" "$stage/usr/bin/$applet"
done < <("$busybox" --list)
ln -sfn "$busybox" "$stage/bin/busybox"
ln -sfn "$busybox" "$stage/bin/sh"
ln -sfn /usr/local/bin/bash "$stage/bin/bash"
# The host-side agent installer follows this link within the image.
ln -sfn bin "$stage/sbin"
for tool in nix nix-shell nix-store nix-env nix-build; do
    ln -sfn "/nix/var/nix/profiles/system/sw/bin/$tool" "$stage/usr/local/bin/$tool"
done

# Keep the distro's Nix toolchain, and reuse the AMD64 terminal tools from the
# prepared images. Rex and Bun use the same musl interpreter as Alpine.
for tool in uv uvx gh bun bunx atuin zoxide eza rex neofetch mise herder herdr herdr-core hc fx crush kiro-cli; do
    cp -P "$output/alpine-vm/usr/local/bin/$tool" "$stage/usr/local/bin/$tool"
done
mkdir -p "$stage/usr/local/share/doc"
cp -a "$output/alpine-vm/usr/local/share/doc/"{fx,crush,kiro-cli} "$stage/usr/local/share/doc/"
# Do not follow host-absolute paths when staging guest files.
if [[ ! -d "$stage/lib" || -L "$stage/lib" ]]; then
    rm -f "$stage/lib"
    mkdir -p "$stage/lib"
fi
cp -L "$output/alpine-vm/lib/ld-musl-x86_64.so.1" "$stage/lib/ld-musl-x86_64.so.1"
"$repo/guest/tools/install-vcs-tools.sh" "$stage" x86_64
patchelf=$(nix build --no-link --print-out-paths "$ref#patchelf")/bin/patchelf
PATCHELF="$patchelf" "$repo/guest/tools/install-coding-agents.sh" "$stage" x86_64 nixos
cp -a "$output/debian-vm/usr/local/share/oh-my-tmux" "$stage/usr/local/share/"
mkdir -p "$stage/root"
for name in .tmux.conf .tmux.conf.local; do
    ln -sfn "/usr/local/share/oh-my-tmux/$name" "$stage/root/$name"
done
rm -f "$stage/etc/ssl/certs/ca-certificates.crt" "$stage/etc/profile"
cp -L "$output/debian-vm/etc/ssl/certs/ca-certificates.crt" "$stage/etc/ssl/certs/"
cat >"$stage/etc/profile" <<'SH'
export PATH=/usr/local/bin:/nix/var/nix/profiles/system/sw/bin:/bin:/usr/bin:/sbin:/usr/sbin
for profile in /etc/profile.d/*.sh; do
    [ ! -r "$profile" ] || . "$profile"
done
SH
install -m 644 "$repo/guest/lib/console-shell-tools.sh" "$stage/etc/profile.d/unkernel-shell-tools.sh"
install -m 644 "$repo/guest/lib/console-neofetch.sh" "$stage/etc/profile.d/unkernel-neofetch.sh"
install -m 644 "$repo/guest/lib/eza-alias.sh" "$stage/etc/profile.d/unkernel-eza.sh"
printf '%s\n' 'export REX_RUNTIME_DIR=/run/rex' > "$stage/etc/profile.d/unkernel-rex.sh"
install -m 755 "$here/init.sh" "$stage/usr/local/libexec/unkernel-vm-init"
chmod 1777 "$stage/tmp"
"$repo/guest/tools/install-artifact-fs.sh" "$stage" x86_64
"$repo/guest/tools/install-autosuggestions.sh" "$stage" x86_64
"$repo/guest/tools/neovim/install.sh" "$stage" x86_64 "$repo/vendor/downloads/neovim"
mv -T "$stage" "$output/nixos-vm"
trap - EXIT
