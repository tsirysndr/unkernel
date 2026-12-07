#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Stage Alpine executables and their musl closure without changing the guest libc."""
import os
from pathlib import Path
import sys
import tarfile

root = Path(sys.argv[1])
prefix = Path("/opt/kwtools")
dest = root / prefix.relative_to("/")
old = b"/lib/ld-musl-aarch64.so.1\0"
new = b"/opt/kwtools/lib/ld.so\0"
for archive in sys.argv[2:]:
    # APK v2 has separate gzip streams for its signature, control and data.
    with tarfile.open(archive, ignore_zeros=True) as apk:
        for member in apk:
            name = member.name
            if not name.startswith(("lib/", "usr/lib/", "usr/libexec/git-core/",
                                    "usr/bin/", "usr/share/perl5/", "usr/share/git-core/", "usr/share/terminfo/")) and name not in (
                                    "etc/ssl/certs/ca-certificates.crt", "etc/tigrc"):
                continue
            if member.isdir():
                continue
            path = dest / name
            path.parent.mkdir(parents=True, exist_ok=True)
            if member.issym():
                if os.path.isabs(member.linkname):
                    raise ValueError(f"unexpected absolute link: {name}")
                path.unlink(missing_ok=True)
                path.symlink_to(member.linkname)
            elif member.isfile():
                data = apk.extractfile(member).read()
                if data.startswith(b"\x7fELF") and name.startswith(("usr/bin/", "usr/libexec/")):
                    if data.count(old) != 1:
                        raise ValueError(f"unexpected ELF interpreter: {name}")
                    data = data.replace(old, new.ljust(len(old), b"\0"))
                path.write_bytes(data)
                path.chmod(member.mode & 0o777)

(dest / "lib/ld.so").unlink(missing_ok=True)
(dest / "lib/ld.so").symlink_to("ld-musl-aarch64.so.1")
(dest / "etc/ld-musl-aarch64.path").write_text(f"{prefix}/lib:{prefix}/usr/lib\n")
bin_dir = root / "usr/local/bin"
bin_dir.mkdir(parents=True, exist_ok=True)
for name in ("git", "git-upload-pack", "git-receive-pack", "git-upload-archive", "tig", "tmux"):
    wrapper = bin_dir / name
    wrapper.unlink(missing_ok=True)
    wrapper.write_text(f"""#!/bin/sh
export GIT_EXEC_PATH="${{GIT_EXEC_PATH:-{prefix}/usr/libexec/git-core}}"
export GIT_TEMPLATE_DIR="${{GIT_TEMPLATE_DIR:-{prefix}/usr/share/git-core/templates}}"
if [ -z "${{GIT_SSL_CAINFO:-}}" ] && [ ! -r /etc/ssl/certs/ca-certificates.crt ]; then
    export GIT_SSL_CAINFO={prefix}/etc/ssl/certs/ca-certificates.crt
fi
export TERMINFO_DIRS="${{TERMINFO_DIRS:-/usr/share/terminfo:/lib/terminfo:{prefix}/usr/share/terminfo}}"
exec {prefix}/usr/bin/{name} "$@"
""")
    wrapper.chmod(0o755)


if (dest / "usr/bin/perl").is_file():
    wrapper = bin_dir / "perl"
    wrapper.unlink(missing_ok=True)
    wrapper.write_text(f"""#!/bin/sh
export PERL5LIB="{prefix}/usr/lib/perl5/core_perl:{prefix}/usr/share/perl5/core_perl${{PERL5LIB:+:$PERL5LIB}}"
exec {prefix}/lib/ld.so --library-path {prefix}/usr/lib/perl5/core_perl/CORE:{prefix}/lib:{prefix}/usr/lib {prefix}/usr/bin/perl "$@"
""")
    wrapper.chmod(0o755)
