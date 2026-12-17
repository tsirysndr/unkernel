#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Package an official ARM64 php:<version>-cli-trixie image for mise's HTTP backend.
set -euo pipefail
version=${1:?PHP version}
manifest=$(dirname "$0")/php-cli.json
digest=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))[sys.argv[2]]["image"])' "$manifest" "$version")
image="php@$digest"
out=${2:?output tar.gz}
[[ $image == php@sha256:* && ! -e $out ]]
tmp=$(mktemp "${out}.XXXXXX")
trap 'rm -f "$tmp"' EXIT
docker run --rm -i --platform linux/arm64 "$image" bash -se -- "$version" >"$tmp" <<'GUEST'
set -euo pipefail
test "$(php -r 'echo PHP_VERSION;')" = "$1"
mkdir -p /tmp/runtime/{bin,libexec,ext,conf.d}
cd /tmp/runtime
for tool in php php-cgi phpdbg; do
    cp "/usr/local/bin/$tool" libexec/
    cat >"bin/$tool" <<'WRAPPER'
#!/bin/sh
root=$(dirname "$(dirname "$(readlink -f "$0")")")
export UNKERNEL_PHP_EXTENSIONS="$root/ext"
export PHP_INI_SCAN_DIR="$root/conf.d${PHP_INI_SCAN_DIR:+:$PHP_INI_SCAN_DIR}"
exec "$root/libexec/${0##*/}" "$@"
WRAPPER
    chmod 755 "bin/$tool"
done
cp "$(php-config --extension-dir)"/*.so ext/
cp /usr/local/etc/php/conf.d/*.ini conf.d/
printf '%s\n' 'extension_dir="${UNKERNEL_PHP_EXTENSIONS}"' >conf.d/00-extensions.ini
tar -xOJf /usr/src/php.tar.xz --wildcards 'php-*/LICENSE' >LICENSE
bin/php -r 'exit(extension_loaded("sodium") && new PDO("sqlite::memory:") ? 0 : 1);'
tar --sort=name --mtime=@0 --numeric-owner --owner=0 --group=0 -cf - bin libexec ext conf.d LICENSE | gzip -n
GUEST
mv "$tmp" "$out"
