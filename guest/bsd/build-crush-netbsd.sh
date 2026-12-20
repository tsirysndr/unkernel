#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Build Crush for NetBSD on Unkernel's ARM64 CPU.
set -euo pipefail
source "$(dirname "$0")/../../kernel/tools/env.sh"
output=$(abspath "${1:?output executable required}")
source_archive=${2:-"$vendor/downloads/crush-v1.0.0-source.tar.gz"}
fetch_verified https://codeload.github.com/charmbracelet/crush/tar.gz/refs/tags/v1.0.0 \
    "$source_archive" c0acae1d1870bd524064de36ffad45f0c82e0dbab25a93949b2da75f7a8aadef
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar -xzf "$source_archive" -C "$work"
cd "$work/crush-1.0.0"

# The ARM64 CPU node can be empty. Treat it as unavailable so the
# dependency uses its baseline ARM64 feature set.
go mod download golang.org/x/sys
sysdir=$(go list -m -f '{{.Dir}}' golang.org/x/sys)
cp -R "$sysdir" "$work/x-sys"
chmod -R u+w "$work/x-sys"
python3 - "$work/x-sys/cpu/cpu_netbsd_arm64.go" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
source = path.read_text()
allocation = "\tnodes := make([]sysctlNode, olen/sz)"
if source.count(allocation) != 1:
    raise SystemExit("unexpected x/sys CPU detection source")
source = source.replace(allocation, "\tif olen < sz {\n\t\treturn nil, syscall.ENOENT\n\t}\n" + allocation)
cpuid = "\tout := aarch64SysctlCPUID{}"
if source.count(cpuid) != 1:
    raise SystemExit("unexpected x/sys CPU ID source")
path.write_text(source.replace(cpuid, "\tif len(mib) == 0 {\n\t\treturn nil, syscall.ENOENT\n\t}\n" + cpuid))
PY
go mod edit -replace "golang.org/x/sys=$work/x-sys"
GOOS=netbsd GOARCH=arm64 CGO_ENABLED=0 go build -trimpath \
    -ldflags '-s -w -X github.com/charmbracelet/crush/internal/version.Version=1.0.0' -o "$output" .
