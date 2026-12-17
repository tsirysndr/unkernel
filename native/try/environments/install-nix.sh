#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Run on Linux against a disposable extracted aarch64 NixOS image.
set -euo pipefail
stage=$(realpath "${1:?pass the staged NixOS root}")
[[ $stage != / && -f $stage/nix/var/nix/db/db.sqlite ]]
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# nixos-26.05 at 5d67bbb77f884d1241d78cc7037efa20762c5294, aarch64-linux.
devbox=/nix/store/5g7z0adw92yxm3xx88y333z22cyjkcak-devbox-0.17.2
devenv=/nix/store/h7pigs12ksgz11r4jx2p1x7zff6p7ixc-devenv-2.1.2
flox=/nix/store/mx5s2xprdg5yql4z9z5g7y5f4rvdf4s4-flox-1.21.1
store="local?root=$stage"
nix_copy=(nix --extra-experimental-features nix-command copy --to "$store")
"${nix_copy[@]}" --from https://cache.nixos.org "$devbox" "$devenv"

# The upstream deb includes its own Nix database. Import its verified
# closure into the existing guest database without running the Debian installer.
curl --fail --location --retry 3 -o "$work/flox.deb" \
    https://downloads.flox.dev/by-env/stable/deb/flox-1.21.1.aarch64-linux.deb
echo "9d7081bd1b066d7904468f3e001471ff0f5050c0c3c1926a40ca0362250a6540  $work/flox.deb" | sha256sum --check
dpkg-deb -x "$work/flox.deb" "$work/pkg"
mkdir "$work/source"
tar -xJf "$work/pkg/usr/share/nix/nix.tar.xz" -C "$work/source"
"${nix_copy[@]}" --no-check-sigs --from "local?root=$work/source" "$flox"

mkdir -p "$stage/usr/local/bin" "$stage/nix/var/nix/gcroots/unkernel-dev"
for name in devbox devenv flox; do
    path=${!name}
    test -x "$stage$path/bin/$name"
    ln -sfn "$path" "$stage/nix/var/nix/gcroots/unkernel-dev/$name"
    ln -sfn "$path/bin/$name" "$stage/usr/local/bin/$name"
done
