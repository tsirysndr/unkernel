#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../../.." && pwd)
output=$(realpath -m "${1:?pass an output directory}")
shift
if (( $# == 0 )); then set -- alpine-vm debian-vm ubuntu-vm claude-vm codex-vm; fi
mkdir -p "$output"
context=$(mktemp -d)
cleanup() {
    if [[ -n ${container-} ]]; then docker rm "$container" >/dev/null || :; fi
    if [[ -n ${stage-} ]]; then rm -rf "$stage"; fi
    rm -rf "$context"
}
trap cleanup EXIT
(
    cd "$repo"
    cp --parents kernel/tools/env.sh guest/tools/install-console-tools.sh guest/tools/install-agent-tools.sh \
        guest/lib/{console-neofetch,console-shell-tools,eza-alias}.sh \
        native/examples/bsdkrun/images/{Dockerfile,install.sh,install-packages.sh,install-assistant.sh,init.sh} "$context"
)
for profile do
    case "$profile" in
        alpine-vm) base=alpine:3.23; distro=alpine; assistant= ;;
        debian-vm) base=debian:trixie-slim; distro=debian; assistant= ;;
        ubuntu-vm) base=ubuntu:24.04; distro=ubuntu; assistant= ;;
        arch-vm) base=archlinux:base; distro=arch; assistant= ;;
        fedora-vm) base=fedora:44; distro=fedora; assistant= ;;
        opensuse-vm) base=registry.opensuse.org/opensuse/tumbleweed:latest; distro=opensuse; assistant= ;;
        gentoo-vm) base=gentoo/stage3:amd64-openrc; distro=gentoo; assistant= ;;
        slackware-vm) base=slackware-rootfs; distro=slackware; assistant= ;;
        claude-vm|codex-vm) base=debian:trixie-slim; distro=debian; assistant=${profile%-vm} ;;
        *) echo "Unknown VM profile $profile" >&2; exit 2 ;;
    esac
    exec {profile_lock}>"$output/.$profile.lock"
    flock "$profile_lock"
    if [[ -d "$output/$profile" ]]; then
        exec {profile_lock}>&-
        continue
    fi
    if [[ $distro == slackware ]]; then
        archive="$context/slackware-rootfs.tar.xz"
        if [[ -n ${SLACKWARE_VM_ROOTFS:-} ]]; then
            ln "$SLACKWARE_VM_ROOTFS" "$archive" 2>/dev/null || cp "$SLACKWARE_VM_ROOTFS" "$archive"
        else
            curl -fsSL --retry 3 --max-time 180 \
                'https://images.linuxcontainers.org/images/slackware/current/amd64/default/20261208_23:08/rootfs.tar.xz' \
                -o "$archive"
        fi
        printf '%s  %s\n' 2dd48da1e740c0ffa479791beee37aaaa2b6c465edbb3ce44dcc24c92a9554ff "$archive" | sha256sum -c -
    fi
    docker build --platform linux/amd64 -t "unkernel-local-vm:$profile" \
        --build-arg "BASE=$base" --build-arg "DISTRO=$distro" --build-arg "ASSISTANT=$assistant" \
        -f "$context/native/examples/bsdkrun/images/Dockerfile" "$context"
    stage=$(mktemp -d "$output/.$profile.XXXXXXXX")
    container=$(docker create "unkernel-local-vm:$profile" /bin/true)
    docker export "$container" | tar xf - --no-same-owner --exclude='run/*' --exclude='dev/*' -C "$stage"
    chmod 755 "$stage"
    # The unprivileged worker must be able to clone each image. Preserve
    # group and other permissions while allowing it to read the extracted tree.
    find "$stage" -type d ! -perm -0500 -exec chmod u+rx {} \;
    find "$stage" -type f ! -perm -0400 -exec chmod u+r {} +
    docker rm "$container" >/dev/null
    container=
    mv -T "$stage" "$output/$profile"
    stage=
    exec {profile_lock}>&-
done
