# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Gentoo, Fedora, Slackware and NixOS sandboxes (Debian is Dockerfile). BASE
# is a bsdkrun VM root with the guest images' tools (native/examples/bsdkrun/
# images: build.sh, build-nixos.sh), imported with `docker import`. The build
# context is the repository root, limited by distro.Dockerfile.dockerignore.
ARG BASE
# A static socat for the port forwards of src/unkernel_sandbox/protocol/
# forward.gleam, the same on every libc.
FROM alpine:3.23 AS socat
RUN apk add --no-cache build-base curl linux-headers \
    && curl -fLsS -o socat.tar.gz http://www.dest-unreach.org/socat/download/socat-1.8.1.3.tar.gz \
    && [ "$(sha256sum socat.tar.gz | cut -d' ' -f1)" = 06602ffd591e98c75b3dc1d66f0f19136cc666b0b2d95caad987d6ab2cb28097 ] \
    && tar -xzf socat.tar.gz && cd socat-1.8.1.3 \
    && ./configure --disable-openssl --disable-readline --disable-libwrap LDFLAGS=-static >/dev/null \
    && make -j"$(nproc)" socat >/dev/null && strip socat && ./socat -V | head -1
FROM ${BASE}
ARG NAME
ARG PKG
COPY --from=socat /socat-1.8.1.3/socat /usr/local/bin/socat
COPY native/examples/cloudflare/image/setup-user.sh native/examples/cloudflare/image/sandbox-prompt.sh native/examples/cloudflare/image/bashrc native/examples/cloudflare/image/README native/examples/cloudflare/image/warm-blesh.sh /tmp/kw/
COPY guest/lib/console-neofetch.sh guest/lib/console-shell-tools.sh /tmp/kw/lib/
RUN /bin/bash /tmp/kw/setup-user.sh "$NAME" "$PKG" && /bin/bash /tmp/kw/warm-blesh.sh && rm -rf /tmp/kw
# Tailscale for the sandbox network, as in Dockerfile.
COPY native/examples/cloudflare/image/install-tailscale.sh /tmp/install-tailscale.sh
RUN /bin/sh /tmp/install-tailscale.sh && rm /tmp/install-tailscale.sh
# The helper that backs up and restores /home, as in Dockerfile.
COPY --from=docker.io/cloudflare/sandbox:1.0.3 /usr/local/bin/sandbox-shim /usr/local/bin/sandbox-shim
WORKDIR /home/user
CMD ["sleep", "infinity"]
