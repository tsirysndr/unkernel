#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=$(abspath "${1:?image root required}")
arch=${2:?expected aarch64, x86_64 or zsh}
if [[ -f $dest/etc/gentoo-release && $arch != zsh ]]; then
    "$(dirname "$0")/install-gentoo-bash.sh" "$dest" "$arch"
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cache=$vendor/downloads/autosuggestions
mkdir -p "$cache"
get() {
    local url=$1 name=$2 sum=$3
    if [[ ! -f $cache/$name || $(sha256_of "$cache/$name") != "$sum" ]]; then
        fetch_verified "$url" "$work/$name" "$sum"
        mv -f "$work/$name" "$cache/$name"
    fi
}
base=https://raw.githubusercontent.com/zsh-users/zsh-autosuggestions/v0.7.1
get "$base/zsh-autosuggestions.zsh" zsh-autosuggestions-0.7.1.zsh eec7ba8f7a71414ace0ea0fab0908d005b24cf65d83b169c0ff97815d3cfc51a
get "$base/LICENSE" zsh-autosuggestions-0.7.1.LICENSE 4598a6be0b8d7f2b708da5259d2a30d4e15e59b3c66781bab9e27744a9f859d8
zdir=$dest/usr/local/share/zsh-autosuggestions
mkdir -p "$zdir"
install -m 644 "$cache/zsh-autosuggestions-0.7.1.zsh" "$zdir/zsh-autosuggestions.zsh"
install -m 644 "$cache/zsh-autosuggestions-0.7.1.LICENSE" "$zdir/LICENSE"
case "$arch" in
    zsh) exit 0 ;;
    aarch64)
        bash_sum=ed15292302fa884cb5e077cea1a1d33d6ac1cb52515602702dcee3b3ebd96124
        rl_sum=dd89070c6b59cd8bc2507d34f7d4e839d47fe8ff77edbf47a5cab13e0763ae98 ;;
    x86_64)
        bash_sum=d20de59230bf7a1c5a9654e0441c52ba85d4fd47a3c68e76a3213ff49f04fa6b
        rl_sum=b6186a4c1b9ff2c3fbec88f11156f1b95f3b4afe8a762e8c5aa288cce92c30fc ;;
    *) echo "Unsupported architecture: $arch" >&2; exit 2 ;;
esac
rev=d663277e5cb37259f49f69fa7455cc21946f4d39
get "https://codeload.github.com/wallentx/bash-autosuggestions/tar.gz/$rev" "$rev.tar.gz" 89e503bbeccbb21601fba10690bc6acc53beb6659341343a06dfc2193c25c821
cd "$work"
tar xzf "$cache/$rev.tar.gz" --strip-components=1
patch -p1 < "$root/guest/tools/bash-autosuggestions-redisplay.patch"
base=https://dl-cdn.alpinelinux.org/alpine/v3.23/main/$arch
for pkg in bash-dev-5.3.3-r1 readline-dev-8.3.1-r0; do
    sum=$bash_sum
    [[ $pkg != readline-* ]] || sum=$rl_sum
    get "$base/$pkg.apk" "$pkg-$arch.apk" "$sum"
    tar xzf "$cache/$pkg-$arch.apk" usr/include
done
# Resolve Readline and libc from the running Bash. Linking a second Readline
# would attach the redisplay hook to the wrong editor.
flags=(-D_GNU_SOURCE -Iusr/include -Iusr/include/bash/include -Iusr/include/bash/builtins -Os -fPIC -fno-stack-protector)
if [[ -n $zig ]]; then
    "$zig" cc -target "$arch-linux-musl" "${flags[@]}" -c src/bash_autosuggestions.c -o plugin.o
    "$zig" cc -target "$arch-linux-musl" -shared -nostdlib -s plugin.o -o bash-autosuggestions.so
else
    # VM image builders already require Docker and need no host cross compiler.
    platform=arm64
    [[ $arch != x86_64 ]] || platform=amd64
    docker run --rm --platform "linux/$platform" -v "$work:/src:ro" -w /src alpine:3.23 sh -ec '
        apk add --quiet --no-cache gcc musl-dev >&2
        cc "$@" -shared -nostdlib -s src/bash_autosuggestions.c -o /tmp/plugin.so
        cat /tmp/plugin.so
    ' sh "${flags[@]}" > bash-autosuggestions.so
fi
dir=$dest/usr/local/lib/bash-autosuggestions
mkdir -p "$dir" "$dest/etc/profile.d"
install -m 755 bash-autosuggestions.so "$dir/"
install -m 644 bash-autosuggestions.bash "$dir/"
install -m 755 "$root/guest/lib/console-autosuggestions.sh" "$dest/etc/profile.d/kw-zz-suggestions.sh"
# Interactive non-login sessions skip /etc/profile.d.
for home in "$dest/etc/skel" "$dest/root" "$dest/home/user"; do
    [[ -d $home && ! -L $home ]] || continue
    for rc in "$home/.bashrc" "$home/.zshrc"; do
        hook='. /etc/profile.d/kw-zz-suggestions.sh'
        if [[ ! -L $rc ]] && ! grep -Fxq "$hook" "$rc" 2>/dev/null; then
            printf '\n%s\n' "$hook" >> "$rc"
        fi
    done
done
