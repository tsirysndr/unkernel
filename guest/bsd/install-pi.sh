#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina

# Stage Pi with the host's npm. The guest's native Node runs the staged CLI.
set -eu
umask 022
dest=${1:-/}
system=${2:-$(uname -s | tr '[:upper:]' '[:lower:]')}
node_flags=
case "$system" in
    freebsd) node=/usr/local/bin/node ;;
    netbsd) node=/usr/pkg/bin/node ;;
    openbsd)
        node=/usr/local/bin/node
        # Preserve the guest filesystem's W^X policy.
        node_flags=' --jitless'
        ;;
    *) echo "Unsupported Pi guest: $system" >&2; exit 2 ;;
esac

version=1.9.1
prefix=/usr/local/libexec/unkernel-pi
release=$prefix/$version
cli=node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js
dest=${dest%/}
mkdir -p "$dest$prefix" "$dest/usr/local/bin"
tmp=$(mktemp -d "$dest$prefix/.install.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT

fetch() {
    curl -fLsS --retry 3 --connect-timeout 15 --max-time 120 \
        "https://pi.dev/api/installer/releases/$version/$1" -o "$tmp/package/$1"
    case $(uname -s) in
        FreeBSD|OpenBSD) actual=$(sha256 -q "$tmp/package/$1") ;;
        NetBSD) actual=$(cksum -a SHA256 -q "$tmp/package/$1") ;;
        Darwin) actual=$(shasum -a 256 "$tmp/package/$1") ;;
        *) actual=$(sha256sum "$tmp/package/$1") ;;
    esac
    if [ "${actual%% *}" != "$2" ]; then
        echo "Checksum mismatch for Pi $1" >&2
        return 1
    fi
}

if [ ! -e "$dest$release" ]; then
    mkdir "$tmp/package"
    fetch package.json addb6e39eb3b0abd9097dbff178fe59a3391506f1d43e99acb0943f872419c56
    fetch package-lock.json 0313595e5e2c9fb490f1b2aeb2612e33c46070d2e83f9cec95d74428f397ded8
    cache=${PI_NPM_CACHE:-$tmp/cache}
    mkdir -p "$cache"
    cache=$(cd "$cache" && pwd)
    (
        cd "$tmp/package"
        npm ci --cache "$cache" --omit=dev --include=optional --ignore-scripts \
            --min-release-age=0 --no-audit --no-fund
    )
    test -s "$tmp/package/$cli"
    mv "$tmp/package" "$dest$release"
fi
test -s "$dest$release/$cli"

cat > "$tmp/pi" <<SH
#!/bin/sh
exec "$node"$node_flags "$release/$cli" "\$@"
SH
install -m 755 "$tmp/pi" "$dest/usr/local/bin/pi"
