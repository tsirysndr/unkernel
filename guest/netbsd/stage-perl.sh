#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
stage=$1
archive=$2
prefix=/usr/local/libexec/kw-perl
mkdir -p "$stage$prefix" "$stage/usr/local/bin"
# pkgsrc archives include a pax hdrcharset entry for each member.
set --
if tar --version 2>/dev/null | grep -q 'GNU tar'; then
    set -- --warning=no-unknown-keyword
fi
tar "$@" -xzf "$archive" -C "$stage$prefix" bin/perl lib/perl5/5.44.0
cat > "$stage/usr/local/bin/perl" <<'WRAPPER'
#!/bin/sh
if [ -x /usr/pkg/bin/perl ]; then exec /usr/pkg/bin/perl "$@"; fi
prefix=/usr/local/libexec/kw-perl
core=$prefix/lib/perl5/5.44.0
arch=$core/aarch64-netbsd-thread-multi
export LD_LIBRARY_PATH="$arch/CORE${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export PERL5LIB="${PERL5LIB:+$PERL5LIB:}$arch:$core"
exec "$prefix/bin/perl" "$@"
WRAPPER
chmod 755 "$stage/usr/local/bin/perl"
