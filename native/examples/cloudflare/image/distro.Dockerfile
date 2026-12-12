# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Gentoo, Fedora, Slackware and NixOS sandboxes (Debian is Dockerfile). BASE
# is a bsdkrun VM root with the guest images' tools (native/examples/bsdkrun/
# images: build.sh, build-nixos.sh), imported with `docker import`. The build
# context is the repository root, limited by distro.Dockerfile.dockerignore.
ARG BASE
FROM ${BASE}
ARG NAME
ARG PKG
COPY native/examples/cloudflare/image/setup-user.sh native/examples/cloudflare/image/sandbox-prompt.sh native/examples/cloudflare/image/README native/examples/cloudflare/image/warm-blesh.sh /tmp/kw/
RUN /bin/bash /tmp/kw/setup-user.sh "$NAME" "$PKG" && /bin/bash /tmp/kw/warm-blesh.sh && rm -rf /tmp/kw
# Tailscale for the sandbox network, as in Dockerfile.
COPY native/examples/cloudflare/image/install-tailscale.sh /tmp/install-tailscale.sh
RUN /bin/sh /tmp/install-tailscale.sh && rm /tmp/install-tailscale.sh
# The helper that backs up and restores /home, as in Dockerfile.
COPY --from=docker.io/cloudflare/sandbox:1.0.3 /usr/local/bin/sandbox-shim /usr/local/bin/sandbox-shim
WORKDIR /home/user
CMD ["sleep", "infinity"]
