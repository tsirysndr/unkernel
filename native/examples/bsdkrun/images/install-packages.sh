#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
distro=$1
common='bash sudo ca-certificates curl wget unzip xz-utils zstd git tig perl tmux fzf ripgrep iproute2 net-tools less file btop htop'
case "$distro" in
    alpine)
        apk add --no-cache bash sudo ca-certificates curl wget unzip xz zstd git tig perl tmux fzf ripgrep iproute2 net-tools less file btop htop docker iptables iputils procps vim util-linux gcompat doas python3 binutils libstdc++
        ;;
    arch)
        pacman -Syu --noconfirm --needed bash sudo ca-certificates curl wget unzip xz zstd \
            git tig perl tmux fzf ripgrep iproute2 net-tools less file btop htop docker iptables \
            iputils procps-ng vim util-linux python busybox
        command -v python3 >/dev/null
        pacman -Scc --noconfirm
        ;;
    fedora)
        dnf -y --disable-repo=fedora-cisco-openh264 --setopt=install_weak_deps=False \
            --setopt=fedora.metalink= \
            --setopt='fedora.baseurl=https://dl.fedoraproject.org/pub/fedora/linux/releases/$releasever/Everything/$basearch/os/' \
            --setopt=timeout=25 --setopt=retries=3 install bash sudo ca-certificates curl wget unzip xz zstd \
            git tig perl tmux fzf ripgrep iproute net-tools less file btop htop moby-engine docker-cli \
            iptables iputils procps-ng vim-minimal util-linux python3 busybox
        dnf clean all
        ;;
    opensuse)
        zypper --non-interactive --gpg-auto-import-keys refresh
        zypper --non-interactive install --no-recommends bash sudo ca-certificates curl wget unzip xz zstd \
            git tig perl tmux fzf ripgrep iproute2 net-tools-deprecated less file btop htop docker \
            iptables iputils procps vim-small util-linux python3 busybox
        zypper clean --all
        ;;
    gentoo)
        USE='-X -gtk -qt5 -qt6 -elogind -systemd -policykit' \
        emerge --getbinpkg --binpkg-respect-use=y --jobs=3 --load-average=6 --oneshot app-admin/sudo dev-vcs/git \
            app-misc/tmux sys-process/htop net-misc/iputils sys-apps/iproute2 sys-apps/net-tools \
            app-arch/unzip net-firewall/iptables
        rm -rf /var/cache/binpkgs /var/cache/distfiles /var/db/repos/gentoo
        ;;
    slackware)
        printf '%s\n' 'ca_certificate = /tmp/build-ca-bundle.crt' > /tmp/slackware-wgetrc
        export WGETRC=/tmp/slackware-wgetrc
        printf '%s\n' https://slackware.uk/slackware/slackware64-current/ > /etc/slackpkg/mirrors
        slackpkg -batch=on -default_answer=y update gpg
        slackpkg -batch=on -default_answer=y update
        packages='sudo ca-certificates curl wget unzip xz zstd lz4
            git perl tmux iproute2 net-tools less file btop htop iptables iputils procps-ng vim
            util-linux python3 libevent ncurses gcc make binutils kernel-headers glibc
            nghttp2 nghttp3 ngtcp2 brotli krb5 libidn2 libpsl libssh2 libunistring openldap cyrus-sasl'
        # Match package names before calling slackpkg so "gcc" does not also
        # select the Ada, Go, Fortran, and other compiler frontends.
        exact=$(awk -v packages="$packages" 'BEGIN {
            n=split(packages, items); for(i=1;i<=n;i++) wanted[items[i]]=1
        } $2 in wanted && !seen[$2]++ {print $6}' /var/lib/slackpkg/pkglist)
        test -n "$exact"
        # shellcheck disable=SC2086
        slackpkg -batch=on -default_answer=y install $exact
        curl --version >/dev/null
        rm -rf /var/cache/packages /var/lib/slackpkg /tmp/slackware-wgetrc
        ;;
    debian|ubuntu)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        # Distribution packages supply the console utilities and the VM's Docker daemon.
        # shellcheck disable=SC2086
        apt-get install -y --no-install-recommends $common             busybox iputils-ping procps vim-tiny docker.io iptables build-essential util-linux python3
        if [ "$distro" = debian ]; then
            apt-get install -y --no-install-recommends docker-cli
        fi
        rm -rf /var/lib/apt/lists/*
        ;;
esac
