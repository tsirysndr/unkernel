#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Fetch only the four target linker inputs from the pinned F25 SDK ZIP."""
from pathlib import Path
import hashlib
import os
import subprocess
import sys
import tempfile
import zlib

SDK = ("https://chrome-infra-packages.appspot.com/dl/fuchsia/sdk/core/mac-amd64/"
       "+/version:25.20241125.0.1100")
# Local file-header offset, compressed length, SHA-256 of the uncompressed ELF.
MEMBERS = {
    "arch/arm64/lib/libfdio.so": (107725331, 2417, "e510cf761883835f7fed98fe024f2c4515fb02fda24c94deac34606e531fd324"),
    "arch/arm64/sysroot/lib/Scrt1.o": (128067880, 5761, "727bc1ad9c025040a9266ac6b3d4614cbc06e40f56e4072a0f03fcd25e88c2dc"),
    "arch/arm64/sysroot/lib/libc.so": (128073717, 1608400, "c0699a3fdfa4f79157ad981f29a608c182dc16bbcc683ad23c57b243665235d7"),
    "arch/arm64/sysroot/lib/libzircon.so": (129683113, 2899, "e2f8074c6eff347c740e5770e04ece1ecb32139dffcf9b7654c648a509999098"),
}


def fetch(out):
    out.mkdir(parents=True, exist_ok=True)
    for name, (offset, size, expected) in MEMBERS.items():
        path = out / Path(name).name
        if path.is_file() and hashlib.sha256(path.read_bytes()).hexdigest() == expected:
            continue
        # These ZIP members have no extra fields in their local headers.
        start = offset + 30 + len(name)
        compressed = subprocess.check_output([
            "curl", "-fsSL", "--retry", "2", "--max-filesize", str(size),
            "--range", f"{start}-{start + size - 1}", SDK,
        ])
        data = zlib.decompress(compressed, -15)
        if len(compressed) != size or hashlib.sha256(data).hexdigest() != expected:
            raise ValueError(f"unexpected F25 SDK contents for {name}")
        with tempfile.NamedTemporaryFile(dir=out, delete=False) as tmp:
            tmp.write(data)
        os.replace(tmp.name, path)


if __name__ == "__main__":
    fetch(Path(sys.argv[1]))
