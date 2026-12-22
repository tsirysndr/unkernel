#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
export PATH=/usr/local/bin:/usr/local/sbin:/usr/pkg/bin:/usr/pkg/sbin:/usr/bin:/bin:/usr/sbin:/sbin
export LC_ALL=C
configure_bsd_neofetch() {
    # Virtual hardware may omit product strings. NetBSD also lacks /proc/meminfo.
    sed -e '/model=$(sysctl -n hw.vendor hw.product)/a\
            [[ -n $model ]] || model="$(hostname) (bsdkrun VM)"
' -e '/mem_free=.*MemFree:.*\/proc\/meminfo/c\
                    mem_free=$(LC_ALL=C vmstat -s | awk '\''/bytes per page$/ { size=$1 } /pages free$/ { free_pages=$1 } END { if (size && free_pages != "") print int(size * free_pages / 1048576) }'\'')\
                    [[ -n $mem_free ]] || return
' "$1" > "$2"
}
install_bsd_banner() {
    mkdir -p /usr/local/libexec
    cat >/usr/local/libexec/unkernel-login-banner <<'BANNER'
#!/bin/sh
# Recompose neofetch's two columns using printable rows. SSH may resize the
# PTY during login, so never move the cursor back over previously printed art.
neofetch | awk '
BEGIN { esc=sprintf("%c",27); splitmark=esc "\\[[0-9]+A" esc "\\[[0-9]+D"; sgr=esc "\\[[0-9;]*m" }
{
    line=$0
    if (match(line,splitmark)) { info=1; line=substr(line,RSTART+RLENGTH) }
    gsub(esc "\\[\\??[0-9;]*[ABCDEFGHhlK]", "", line)
    plain=line; gsub(sgr,"",plain); sub(/[[:space:]]+$/,"",plain)
    # Palette swatches are spaces painted with ANSI background colors.
    if (!length(plain) && !(info && line ~ (esc "\\[4([0-7]|8;[0-9;]+)m"))) next
    if (info) { text[++nt]=line }
    else { art[++na]=line; width[na]=length(plain); if(width[na]>widest) widest=width[na] }
}
END {
    for(i=1;i<=na || i<=nt;i++) {
        if (i>nt) { print art[i] esc "[0m"; continue }
        printf "%s%s[0m%*s%s%s[0m\n", art[i],esc,widest-width[i]+2,"",text[i],esc
    }
}'
BANNER
    chmod 755 /usr/local/libexec/unkernel-login-banner
}
crush_installer=${1:-$(dirname "$0")/../../../../guest/bsd/install-crush.sh}
pi_installer=${2:-$(dirname "$crush_installer")/install-pi.sh}
test -r "$crush_installer"
test -r "$pi_installer"
os=$(uname -s)
tools='bash sudo curl wget unzip zstd zoxide eza ripgrep fzf gh tig tmux htop atuin'
case "$os" in
    FreeBSD)
        export ASSUME_ALWAYS_YES=yes COMPRESSION_LEVEL=3
        pkg bootstrap -y
        pkg update -r FreeBSD-ports
        available=$(pkg rquery -r FreeBSD-ports '%n')
        tools="$tools git perl5"
        pi_packages='node24 npm-node24'
        install_packages() { pkg install -y -U -r FreeBSD-ports "$@"; }
        clean_packages() { pkg clean -ay; }
        ;;
    NetBSD)
        certctl rehash
        release=$(uname -r | awk -F. '{print $1 "." ($2 == 99 ? 0 : $2)}')
        repo=${NETBSD_PKG_REPO:-https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/x86_64/$release/All}
        if ! command -v pkgin >/dev/null 2>&1; then
            summary=$(mktemp)
            ftp -o "$summary" "$repo/pkg_summary.gz"
            bootstrap=$(gzip -dc "$summary" | awk -F= '$1 == "PKGNAME" && $2 ~ /^pkgin-[0-9]/ {print $2; exit}')
            rm -f "$summary"
            test -n "$bootstrap"
            PKG_PATH="$repo" pkg_add "$repo/$bootstrap.tgz"
        fi
        mkdir -p /usr/pkg/etc/pkgin
        printf '%s\n' "$repo" >/usr/pkg/etc/pkgin/repositories.conf
        pkgin -y update
        available=$(pkgin avail | awk '{n=$1; sub(/-[0-9][^-]*$/, "", n); print n}')
        tools="$tools git-base perl"
        tools="$tools bash-completion"
        pi_packages=nodejs
        install_packages() { pkgin -y install "$@"; }
        clean_packages() { pkgin -y clean; }
        ;;
    *) echo "Unsupported BSD guest: $os" >&2; exit 2 ;;
esac

uv=$(printf '%s\n' "$available" | grep -E '^py[0-9]+-uv$' | sort | tail -1)
set --
for tool in $tools $uv; do
    if printf '%s\n' "$available" | grep -Fxq "$tool"; then
        set -- "$@" "$tool"
    else
        echo "No $tool package for $os"
    fi
done
# Pi is part of the base image, so a missing runtime must fail the build.
install_packages "$@" neovim btop $pi_packages
btop --version
clean_packages
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
/bin/sh "${3:-$(dirname "$crush_installer")/../tools/neovim/install.sh}" / bsd "$tmp/neovim-cache"
nvim --headless '+lua if not (LazyVim and jit) then vim.cmd([[cquit 1]]) end' +qa
/bin/sh "$crush_installer"
/usr/local/bin/crush --version
/bin/sh "$pi_installer"
/usr/local/bin/pi --version
command -v bash
command -v curl
command -v tmux
command -v perl

fetch() {
    curl -fLsS --retry 3 --connect-timeout 15 --max-time 120 "$1" -o "$tmp/$2"
    if [ "$(sha256 -q "$tmp/$2")" != "$3" ]; then
        echo "Checksum mismatch for $2" >&2
        return 1
    fi
}
install -d /usr/local/bin /usr/local/share/oh-my-tmux
if [ "$os" = NetBSD ]; then
    guest_dir=$(dirname "$crush_installer")/..
    rev=d663277e5cb37259f49f69fa7455cc21946f4d39
    fetch "https://codeload.github.com/wallentx/bash-autosuggestions/tar.gz/$rev" suggestions.tar.gz \
        89e503bbeccbb21601fba10690bc6acc53beb6659341343a06dfc2193c25c821
    tar -xzf "$tmp/suggestions.tar.gz" -C "$tmp"
    (cd "$tmp/bash-autosuggestions-$rev" && patch -p1) < "$guest_dir/tools/bash-autosuggestions-redisplay.patch"
    src=$tmp/bash-autosuggestions-$rev
    cc -O2 -fPIC -shared -I/usr/pkg/include -I/usr/pkg/include/bash \
        -I/usr/pkg/include/bash/include -I/usr/pkg/include/bash/builtins \
        "$src/src/bash_autosuggestions.c" -o "$src/bash-autosuggestions.so"
    dir=/usr/local/lib/bash-autosuggestions
    install -d "$dir"
    install -m 755 "$src/bash-autosuggestions.so" "$dir/"
    install -m 644 "$src/bash-autosuggestions.bash" "$dir/"
    install -m 644 "$guest_dir/lib/console-autosuggestions.sh" "$dir/init.sh"
    bash -c 'enable -f "$1/bash-autosuggestions.so" bash_autosuggestions' bash "$dir"
fi
if [ "$os" = NetBSD ] && [ -n "$uv" ]; then
    python=${uv#py3}
    python=3.${python%-uv}
    for tool in uv uvx; do
        executable=$(command -v "$tool-$python")
        ln -sf "$executable" "/usr/local/bin/$tool"
    done
fi
fetch https://raw.githubusercontent.com/dylanaraps/neofetch/7.1.0/neofetch neofetch \
    3dc33493e54029fb1528251552093a9f9a2894fcf94f9c3a6f809136a42348c7
configure_bsd_neofetch "$tmp/neofetch" "$tmp/neofetch.bsd"
install -m 755 "$tmp/neofetch.bsd" /usr/local/bin/neofetch
rev=58a3dcc0d718ec0fa1c0d5a2fddd640a1ad7a5b7
fetch "https://codeload.github.com/gpakosz/.tmux/tar.gz/$rev" tmux.tar.gz \
    5189baec2b8ba2cea62008faf959b1ea20fd394b09a277e0c78d61a8d092390c
for file in .tmux.conf .tmux.conf.local LICENSE.MIT; do
    tar -xzOf "$tmp/tmux.tar.gz" ".tmux-$rev/$file" > "/usr/local/share/oh-my-tmux/$file"
done
for file in .tmux.conf .tmux.conf.local; do
    [ -e "/root/$file" ] || ln -s "/usr/local/share/oh-my-tmux/$file" "/root/$file"
done
if [ "$os" = FreeBSD ]; then
    rev=fd6318a2a8b1aeb29f554dc25d55aaaa8febbdb0
    fetch "https://blob.superlogical.com/download/rex/stable/$rev/rex-freebsd-amd64.tar.gz" rex.tar.gz \
        98a9d9982f3f9e25862bfe8572db25f315d4acaa4d167c3d7909953d19acdcd5
    tar -xzOf "$tmp/rex.tar.gz" rex > /usr/local/bin/rex
    chmod 755 /usr/local/bin/rex
    pw usermod root -s "$(command -v bash)"
else
    usermod -s "$(command -v bash)" root
fi

cat >/root/.bash_profile <<'SH'
[ ! -r "$HOME/.profile" ] || . "$HOME/.profile"
export PATH=/usr/local/bin:/usr/local/sbin:/usr/pkg/bin:/usr/pkg/sbin:$PATH
case $- in
    *i*)
        command -v zoxide >/dev/null && eval "$(zoxide init bash)"
        command -v atuin >/dev/null && eval "$(atuin init bash)"
        command -v eza >/dev/null && alias ls='eza -l'
        . /usr/local/share/unkernel-bsd-prompt.sh
        if [ -t 1 ]; then
            if [ -x /usr/local/libexec/unkernel-login-banner ]; then
                /usr/local/libexec/unkernel-login-banner
            else
                neofetch
            fi
        fi
        ;;
esac
SH
cat >/usr/local/share/unkernel-bsd-prompt.sh <<'PROMPT'
export LANG="${LANG:-C.UTF-8}"
case $- in
    *i*)
        if [ -z "${BASH_COMPLETION_VERSINFO+x}" ] && [ -r /usr/pkg/share/bash-completion/bash_completion ]; then
            if [ "${LANG-}" = C.UTF-8 ] && [ -z "${LC_ALL-}${LC_COLLATE-}" ]; then export LC_COLLATE=C; fi
            . /usr/pkg/share/bash-completion/bash_completion
        fi
        if [ -n "${BASH_VERSION-}" ] && [ -r /usr/local/lib/bash-autosuggestions/init.sh ]; then
            . /usr/local/lib/bash-autosuggestions/init.sh
        fi
        PS1='\[\e[38;2;123;110;248m\]\u@sandbox\[\e[0m\]:\w\$ ' ;;
esac
PROMPT
hook='. /usr/local/share/unkernel-bsd-prompt.sh'
if ! grep -Fqx "$hook" /root/.bashrc 2>/dev/null; then
    printf '\n%s\n' "$hook" >> /root/.bashrc
fi
install_bsd_banner
mkdir -p /etc/profile.d
touch /etc/profile.d/unkernel-neofetch.sh
