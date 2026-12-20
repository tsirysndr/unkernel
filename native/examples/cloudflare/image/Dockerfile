# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Debian trixie with the tools and shell setup of the unkernel Debian image.
# The build context is the repository root (wrangler.jsonc), limited by
# Dockerfile.dockerignore.
FROM debian:trixie

ENV DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        bash-completion build-essential ca-certificates curl dnsutils file git htop \
        iproute2 iputils-ping jq less locales man-db nano openssh-client perl procps \
        python3 python3-pip python3-venv socat sudo tig tmux unzip vim wget xz-utils zip zstd \
    && rm -rf /var/lib/apt/lists/*

COPY native/examples/cloudflare/image/install-tools.sh /tmp/kw/
RUN /tmp/kw/install-tools.sh

# Coding agents and agent tools: the guest images' installers, for x86_64.
COPY guest/tools/neovim /tmp/kw/guest/tools/neovim
RUN --mount=type=cache,target=/var/cache/unkernel-neovim /tmp/kw/guest/tools/neovim/install.sh / x86_64 /var/cache/unkernel-neovim

COPY kernel/tools/env.sh /tmp/kw/kernel/tools/
COPY guest/tools/install-copilot.sh guest/tools/install-stencil.sh guest/tools/start-tern.sh guest/tools/install-coding-agents.sh guest/tools/install-agent-tools.sh guest/tools/install-vcs-tools.sh guest/tools/install-artifact-fs.sh /tmp/kw/guest/tools/
RUN --mount=type=cache,target=/root/.cache/go-build --mount=type=cache,target=/root/go/pkg/mod /tmp/kw/guest/tools/install-artifact-fs.sh / x86_64 \
    && /tmp/kw/guest/tools/install-vcs-tools.sh / x86_64 /tmp/kw/cache \
    && /tmp/kw/guest/tools/install-coding-agents.sh / x86_64 glibc /tmp/kw/cache \
    && /tmp/kw/guest/tools/install-agent-tools.sh / x86_64 /tmp/kw/cache \
    && rm -rf /tmp/kw

# Shell setup shared with the guest images: TERM, PATH, eza,
# zoxide and atuin, neofetch at login, and the profile files in non-login
# shells too. The prompt is the purple user@sandbox of the bsdkrun VMs.
COPY native/examples/cloudflare/image/sandbox-prompt.sh /etc/profile.d/kw-prompt.sh
COPY guest/base/rootfs/etc/profile.d/kw-term.sh /etc/profile.d/kw-term.sh
COPY guest/base/rootfs/etc/profile.d/kw-path.sh /etc/profile.d/kw-path.sh
COPY guest/lib/eza-alias.sh /etc/profile.d/kw-eza.sh
COPY guest/lib/console-shell-tools.sh /etc/profile.d/kw-zz-shell-tools.sh
COPY guest/lib/console-neofetch.sh /etc/profile.d/kw-neofetch.sh
COPY guest/tools/homebrew-profile.sh /etc/profile.d/kw-homebrew.sh
COPY guest/base/rootfs/usr/lib/kw/shrc /usr/lib/kw/shrc
COPY --chmod=440 guest/distro/debian/rootfs/etc/sudoers.d/kw-user /etc/sudoers.d/kw-user
COPY native/examples/cloudflare/image/README /tmp/README
RUN sed -e 's/@NAME@/Debian trixie/' -e 's/@PKG@/sudo apt install/' /tmp/README > /etc/skel/README && rm /tmp/README \
    && printf '\n%s\n%s\n' '# unkernel: the kw profile files in interactive shells that are not login shells too' \
        '[ -r /usr/lib/kw/shrc ] && . /usr/lib/kw/shrc' >> /etc/bash.bashrc \
    && sed -i 's/^\(    PS1=.*\)$/    :  # unkernel: the prompt is \/etc\/profile.d\/kw-prompt.sh'"'"'s/' /etc/skel/.bashrc \
    && printf '\n%s\n' '. /etc/profile.d/kw-eza.sh' >> /etc/skel/.bashrc \
    && useradd --create-home --uid 1000 --shell /bin/bash --groups sudo user \
    && chmod 700 /home/user

# Homebrew in the standard Linux prefix, owned by the user, with its
# Portable Ruby fetched at build time.
RUN mkdir -p /home/linuxbrew/.linuxbrew/bin \
    && git -c advice.detachedHead=false clone --quiet --depth=1 --branch 7.0.20 \
        https://github.com/Homebrew/brew.git /home/linuxbrew/.linuxbrew/Homebrew \
    && ln -s ../Homebrew/bin/brew /home/linuxbrew/.linuxbrew/bin/brew \
    && printf '#!/bin/sh\nexec /home/linuxbrew/.linuxbrew/bin/brew "$@"\n' > /usr/local/bin/brew \
    && chmod 755 /usr/local/bin/brew \
    && chown -R user:user /home/linuxbrew \
    && su user -c 'HOMEBREW_NO_ANALYTICS=1 brew --version' \
    && rm -rf /home/user/.cache

# ble.sh line editing in interactive bash.
COPY guest/tools/neovim /tmp/kw/guest/tools/neovim
RUN --mount=type=cache,target=/var/cache/unkernel-neovim /tmp/kw/guest/tools/neovim/install.sh / x86_64 /var/cache/unkernel-neovim

COPY kernel/tools/env.sh /tmp/kw/kernel/tools/
COPY guest/tools/install-blesh.sh /tmp/kw/guest/tools/
COPY native/examples/cloudflare/image/setup-shell.sh native/examples/cloudflare/image/warm-blesh.sh /tmp/kw/setup/
RUN /tmp/kw/setup/setup-shell.sh && /tmp/kw/setup/warm-blesh.sh && rm -rf /tmp/kw

# Tailscale for the sandbox network.
COPY native/examples/cloudflare/image/install-tailscale.sh /tmp/install-tailscale.sh
RUN /tmp/install-tailscale.sh && rm /tmp/install-tailscale.sh

# The helper that backs up and restores /home (src/index.js, DirectoryBackup).
# Its tag matches the @cloudflare/sandbox version in package.json.
COPY --from=docker.io/cloudflare/sandbox:1.0.3 /usr/local/bin/sandbox-shim /usr/local/bin/sandbox-shim

WORKDIR /home/user
CMD ["sleep", "infinity"]
