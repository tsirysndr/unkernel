#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Install the x86_64 builds of the command-line tools that the aarch64 guest
# images carry (guest/tools/install-dev-tools.sh), at the same versions.
set -euo pipefail
bin=/usr/local/bin
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$bin" /usr/local/libexec /usr/local/share/doc

get() {
    curl -fLsS --retry 3 --retry-all-errors -o "$tmp/archive" "$1"
    echo "$2  $tmp/archive" | sha256sum -c --quiet
}
github() { get "https://github.com/$1/releases/download/$2" "$3"; }

github astral-sh/uv 0.13.13/uv-x86_64-unknown-linux-gnu.tar.gz \
    f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9
tar -xzf "$tmp/archive" -C "$bin" --strip-components=1 uv-x86_64-unknown-linux-gnu/uv uv-x86_64-unknown-linux-gnu/uvx

github cli/cli v2.106.1/gh_2.106.1_linux_amd64.tar.gz \
    1bbab1a7006c882dcfb729ea48dd592958b0a681b38da26692018f941955266d
tar -xzOf "$tmp/archive" gh_2.106.1_linux_amd64/bin/gh > "$bin/gh"

github BurntSushi/ripgrep 16.0.0/ripgrep-16.0.0-x86_64-unknown-linux-musl.tar.gz \
    54268ab4643c00a290a29b0086066d64b3f56236dd805ec64629a86f9bd29fd0
tar -xzOf "$tmp/archive" ripgrep-16.0.0-x86_64-unknown-linux-musl/rg > "$bin/rg"

github junegunn/fzf v0.75.0/fzf-0.75.0-linux_amd64.tar.gz \
    0d6640f83582d991cf429754baad64b07e3a4e439a6019670f4b91da1314141c
tar -xzOf "$tmp/archive" fzf > "$bin/fzf"

github cargo-bins/cargo-quickinstall eza-0.23.5/eza-0.23.5-x86_64-unknown-linux-musl.tar.gz \
    a3ff83e52ce5afae94d222c25379632d358f4eb5122e960bfe01312bc5f5c379
tar -xzOf "$tmp/archive" eza > "$bin/eza"

github ajeetdsouza/zoxide v0.11.0/zoxide-0.11.0-x86_64-unknown-linux-musl.tar.gz \
    566b8401ac2bf1bb8e3c7f823fc7061624b86ad330862ba99bcebd478dce19b0
tar -xzOf "$tmp/archive" zoxide > "$bin/zoxide"

github atuinsh/atuin v18.26.0/atuin-x86_64-unknown-linux-gnu.tar.gz \
    46c3881c3ed7e1d9e4172c0b291a51a15b8286747550602ad76195d4223a1508
tar -xzOf "$tmp/archive" atuin-x86_64-unknown-linux-gnu/atuin > "$bin/atuin"

github oven-sh/bun bun-v1.4.5/bun-linux-x64.zip \
    94559b3b528995a49452f9f2404cec74f2efd7d06e0a000a8cd214b02c3666eb
unzip -p "$tmp/archive" bun-linux-x64/bun > "$bin/bun"
ln -sfn bun "$bin/bunx"

github jdx/mise v2026.12.3/mise-v2026.12.3-linux-x64.tar.xz \
    f6efaa3345cd9ea3d757e0e9571139967cd321034fe898307e498ecd2a169e9e
tar -xJOf "$tmp/archive" mise/bin/mise > "$bin/mise"

github herder-sh/herder v0.27.3/herder-0.27.3-x86_64-unknown-linux-musl.tar.gz \
    4dac83107a2ecfe47a031a7cae91ee5248999eac398a5aa57a3f58ffe44e0ff2
tar -xzOf "$tmp/archive" herder-0.27.3-x86_64-unknown-linux-musl/herder > "$bin/herder"

get https://releases.herdr.dev/core/0.1.23/herdr-core-linux-x86_64.tar.gz \
    c2779a183d8dae5183e08a3492b7fcb24e95d5da26386428365a884a9c02066d
tar -xzOf "$tmp/archive" herdr-core > "$bin/herdr-core"
mkdir -p /usr/local/share/doc/herdr-core
tar -xzf "$tmp/archive" -C /usr/local/share/doc/herdr-core LICENSE THIRD-PARTY-NOTICES
ln -sfn herdr-core "$bin/hc"

github herdrdev/herdr v0.9.5/herdr-linux-x86_64 \
    14d9e8bc8b4a9e0118d77c32266f76d461f09b40342eb23752960bd89f59929d
install -m 755 "$tmp/archive" "$bin/herdr"

# Rex at the revision of the guest images (guest/tools/install-rex.sh).
get https://blob.superlogical.com/download/rex/stable/fd6318a2a8b1aeb29f554dc25d55aaaa8febbdb0/rex-linux-amd64.tar.gz \
    5edbd023e837b88cc376b547ac0c8408091930ba61cb941e5b429da1e22a19ac
tar -xzOf "$tmp/archive" rex > "$bin/rex"

get https://raw.githubusercontent.com/dylanaraps/neofetch/7.1.0/neofetch \
    3dc33493e54029fb1528251552093a9f9a2894fcf94f9c3a6f809136a42348c7
install -m 755 "$tmp/archive" "$bin/neofetch"

# oh-my-tmux, linked from each home as in the guest images
# (guest/tools/install-console-tools.sh).
rev=58a3dcc0d718ec0fa1c0d5a2fddd640a1ad7a5b7
get "https://codeload.github.com/gpakosz/.tmux/tar.gz/$rev" \
    5189baec2b8ba2cea62008faf959b1ea20fd394b09a277e0c78d61a8d092390c
share=/usr/local/share/oh-my-tmux
mkdir -p "$share"
for file in .tmux.conf .tmux.conf.local LICENSE.MIT; do
    tar -xzOf "$tmp/archive" ".tmux-$rev/$file" > "$share/$file"
done
for home in /root /etc/skel; do
    ln -sfn "$share/.tmux.conf" "$home/.tmux.conf"
    ln -sfn "$share/.tmux.conf.local" "$home/.tmux.conf.local"
done

chmod 755 "$bin"/{uv,uvx,gh,rg,fzf,eza,zoxide,atuin,bun,mise,herder,herdr-core,rex}
