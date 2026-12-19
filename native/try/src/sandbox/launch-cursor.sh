# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
if command -v cursor-agent >/dev/null 2>&1; then exec cursor-agent; fi

# Older, pinned Try disks keep their original filesystem. Cache the matching
# ARM64 bundle on the user's writable disk the first time Cursor is opened.
sha=c5532ce6ae0d3c4f4a492b3bbfbf0e4e0c25f1793a4b4d103bfe673c2b3463e0
cache=${XDG_DATA_HOME:-"$HOME/.local/share"}/unkernel/cursor
launcher="$cache/$sha/cursor-2026.12.15-99da7c2/cursor-agent"
if [ ! -x "$launcher" ]; then
    mkdir -p "$cache"
    stage=$(mktemp -d "$cache/.install.XXXXXX")
    trap 'rm -rf "$stage"' EXIT
    printf '%s\n' 'Downloading Cursor for this sandbox…'
    curl --fail --location --retry 2 --output "$stage/package.gz" \
        "https://try-images.tsiry-sandratraina.com/tools/cursor-$sha.tar.gz"
    (cd "$stage" && printf '%s  package.gz\n' "$sha" | sha256sum -c -)
    mkdir "$stage/tools"
    tar -xzf "$stage/package.gz" -C "$stage/tools"
    mv -T "$stage/tools" "$cache/$sha" || test -x "$launcher"
    rm -rf "$stage"
    trap - EXIT
fi
exec "$launcher"
