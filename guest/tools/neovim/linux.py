# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Install Neovim with a private musl runtime on glibc and musl guests."""
import os
from pathlib import Path
import shutil
import sys
import tarfile

root = Path(sys.argv[1])
arch = sys.argv[2]
prefix = "/opt/nvim"
dest = root / prefix.lstrip("/")
for archive in sys.argv[3:]:
    with tarfile.open(archive, ignore_zeros=True) as apk:
        for member in apk:
            name = member.name
            if name != "usr/bin/nvim" and not name.startswith(("lib/", "usr/lib/", "usr/share/nvim/")):
                continue
            if ".." in Path(name).parts or member.isdir():
                continue
            path = dest / name
            path.parent.mkdir(parents=True, exist_ok=True)
            if member.issym():
                if os.path.isabs(member.linkname):
                    raise ValueError(f"unexpected absolute link in {name}")
                path.unlink(missing_ok=True)
                path.symlink_to(member.linkname)
            elif member.isfile():
                with apk.extractfile(member) as src, path.open("wb") as out:
                    shutil.copyfileobj(src, out)
                path.chmod(member.mode & 0o777)

# Keep /proc/self/exe usable for Neovim child processes.
editor = dest / "usr/bin/nvim"
binary = editor.read_bytes()
old = f"/lib/ld-musl-{arch}.so.1\0".encode()
if binary.count(old) != 1:
    raise ValueError("unexpected Neovim interpreter")
binary = binary.replace(old, b"/opt/nvim/lib/ld.so\0".ljust(len(old), b"\0"))
# Alpine links LPeg by absolute path. Resolve it from the private library path.
lpeg = b"/usr/lib/lua/5.1/lpeg.so\0"
if binary.count(lpeg) != 1:
    raise ValueError("unexpected Neovim LPeg dependency")
editor.write_bytes(binary.replace(lpeg, b"lpeg.so\0".ljust(len(lpeg), b"\0")))
loader = dest / "lib/ld.so"
loader.unlink(missing_ok=True)
loader.symlink_to(f"ld-musl-{arch}.so.1")
(dest / "etc").mkdir(exist_ok=True)
(dest / f"etc/ld-musl-{arch}.path").write_text(f"{prefix}/lib:{prefix}/usr/lib:{prefix}/usr/lib/lua/5.1\n")
wrapper = root / "usr/local/bin/nvim"
wrapper.parent.mkdir(parents=True, exist_ok=True)
wrapper.write_text(f'#!/bin/sh\nexport VIMRUNTIME={prefix}/usr/share/nvim/runtime\nexec {prefix}/usr/bin/nvim "$@"\n')
wrapper.chmod(0o755)
