# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
ARG BASE=alpine:3.23
FROM alpine:3.23 AS trust
RUN apk add --no-cache busybox-static make
FROM scratch AS slackware-rootfs
RUN --mount=from=trust,source=/bin/busybox.static,target=/busybox \
    --mount=source=slackware-rootfs.tar.xz,target=/image.tar.xz \
    ["/busybox", "tar", "-xJf", "/image.tar.xz", "-C", "/", "--exclude=./etc/hosts", "--exclude=./etc/hostname", "--exclude=./etc/resolv.conf"]
FROM ${BASE} AS distro
ARG DISTRO
COPY --from=trust /etc/ssl/certs/ca-certificates.crt /tmp/build-ca-bundle.crt
RUN if [ "$DISTRO" = gentoo ]; then emerge-webrsync; fi
COPY native/examples/bsdkrun/images/install-packages.sh /tmp/install-packages.sh
RUN /bin/sh /tmp/install-packages.sh "$DISTRO" && rm /tmp/install-packages.sh /tmp/build-ca-bundle.crt
COPY kernel/tools/env.sh /src/kernel/tools/env.sh
COPY guest/tools/install-console-tools.sh guest/tools/install-agent-tools.sh guest/tools/install-vcs-tools.sh guest/tools/install-copilot.sh guest/tools/install-stencil.sh guest/tools/start-tern.sh guest/tools/install-coding-agents.sh /src/guest/tools/
COPY guest/lib/console-neofetch.sh guest/lib/console-shell-tools.sh guest/lib/eza-alias.sh /src/guest/lib/
COPY --from=trust /bin/busybox.static /src/busybox
COPY --from=trust /usr/bin/make /lib/ld-musl-x86_64.so.1 /src/
COPY native/examples/bsdkrun/images/install.sh native/examples/bsdkrun/images/init.sh /src/
RUN --mount=type=cache,id=unkernel-vm-coding-agents,target=/var/cache/unkernel-coding-agents \
    /bin/sh /src/install.sh "$DISTRO" && rm -rf /src
