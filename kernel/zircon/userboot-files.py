#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Extract the matched F25 userboot/vDSO pair without syncing a product bundle."""
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import zlib

# terminal.qemu-arm64 25.20241125.0.1100, at the zircon.sh source revision.
URL = "https://storage.googleapis.com/fuchsia-public-artifacts-release/builds/8725468970692900801/images/fuchsia.zbi"
IMAGE_SHA256 = "e5a5c90b41a0ec007a70b72ca59d616e9002577c7f690e6df69e0ead9bbcc788"
OFFSET, LENGTH = 256040, 1625643
FILES = {
    "userboot": "e3c84379b14e8e81ff94029c5223913ca3af8e9865a64c2064a21f8b3ec72e69",
    "vdso": "684e2bb5c4eb78e0b90b8c8a934bb07521542202d32fa06951a19018e1ee9deb",
}

def extract():
    last = OFFSET + 32 + LENGTH - 1
    packet = subprocess.check_output([
        "curl", "-fsSL", "--retry", "2", "--max-time", "90", "--max-filesize", "22000000",
        "--range", f"{OFFSET}-{last}", f"{URL}?kstr=1",
    ])
    if packet.startswith(b"BOOT"):  # Some proxies return the full object.
        packet = packet[OFFSET:last + 1]
    kind, size, unpacked, _, _, _, magic, crc = struct.unpack_from("<8I", packet)
    payload = packet[32:]
    if (kind != int.from_bytes(b"KSTR", "little") or magic != 0xb5781729
            or size != LENGTH or len(payload) != LENGTH
            or zlib.crc32(payload, zlib.crc32(packet[:28] + bytes(4))) != crc
            or unpacked != 3969024):
        raise ValueError("unexpected kernel storage item")
    fs = subprocess.check_output(["zstd", "-dqc"], input=payload)
    magic, dirsize, _, _ = struct.unpack_from("<4I", fs)
    if len(fs) != unpacked or magic != 0xa56d3ff9 or dirsize > len(fs) - 16:
        raise ValueError("unexpected kernel storage filesystem")
    entries = {}
    pos = 16
    while pos < 16 + dirsize:
        length, size, offset = struct.unpack_from("<3I", fs, pos)
        if not 2 <= length <= 256 or pos + 12 + length > 16 + dirsize:
            raise ValueError("invalid kernel storage directory")
        name = fs[pos + 12:pos + 12 + length]
        for key in FILES:
            if name == f"zircon/{key}\0".encode():
                entries[key] = fs[offset:offset + size]
        pos += (12 + length + 3) & ~3
    for key, digest in FILES.items():
        if hashlib.sha256(entries[key]).hexdigest() != digest:
            raise ValueError(f"unexpected {key} digest")
    return entries

def main(cache, build):
    if any(not (cache / f"{k}.elf").is_file() or
           hashlib.sha256((cache / f"{k}.elf").read_bytes()).hexdigest() != v
           for k, v in FILES.items()):
        for name, data in extract().items():
            with tempfile.NamedTemporaryFile(dir=cache, delete=False) as f:
                f.write(data)
            os.replace(f.name, cache / f"{name}.elf")
    for name in FILES:
        data = (cache / f"{name}.elf").read_bytes()
        # Keep file offsets intact, omit debug sections past the last load segment.
        phoff, = struct.unpack_from("<Q", data, 32)
        entsize, count = struct.unpack_from("<HH", data, 54)
        end = phoff + entsize * count
        for i in range(count):
            kind, _, offset, _, _, size = struct.unpack_from("<II4Q", data, phoff + i * entsize)
            if kind == 1:
                end = max(end, offset + size)
        (build / f"{name}.load").write_bytes(data[:end])

def terminal_image(dest):
    def valid(path):
        if not path.is_file():
            return False
        with path.open("rb") as image:
            digest = hashlib.sha256()
            for block in iter(lambda: image.read(1 << 20), b""):
                digest.update(block)
            return digest.hexdigest() == IMAGE_SHA256

    if valid(dest):
        return
    with tempfile.TemporaryDirectory(dir=dest.parent) as temp:
        download = Path(temp) / "fuchsia.zbi"
        subprocess.run(["curl", "-fsSL", "--retry", "2", "--max-filesize", "22000000",
                        "-o", download, URL], check=True)
        if not valid(download):
            raise ValueError("F25 terminal ZBI checksum mismatch")
        os.replace(download, dest)


if __name__ == "__main__":
    if sys.argv[1] == "--terminal":
        terminal_image(Path(sys.argv[2]))
    else:
        main(Path(sys.argv[1]), Path(sys.argv[2]))
