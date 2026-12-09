#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
case "$1" in
    '') exit 0 ;;
    codex)
        curl -fLsS --retry 3 https://github.com/openai/codex/releases/download/rust-v0.174.0/codex-x86_64-unknown-linux-musl.tar.gz -o /tmp/agent.tar.gz
        tar -xzOf /tmp/agent.tar.gz codex-x86_64-unknown-linux-musl > /usr/local/bin/codex
        rm /tmp/agent.tar.gz
        chmod 755 /usr/local/bin/codex
        codex --version
        ;;
    claude)
        curl -fLsS --retry 3 https://downloads.claude.ai/claude-code-releases/2.1.332/linux-x64/claude.zst -o /tmp/agent.zst
        zstd -dq -c /tmp/agent.zst > /usr/local/bin/claude
        rm /tmp/agent.zst
        chmod 755 /usr/local/bin/claude
        claude --version
        ;;
    *) exit 2 ;;
esac
