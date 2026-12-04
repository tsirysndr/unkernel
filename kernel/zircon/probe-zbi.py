#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Package the arm64 bootstrap probe in an uncompressed F25 data ZBI."""
import struct
import sys
import zlib
from pathlib import Path

elf = Path(sys.argv[1]).read_bytes()
name = b"bin/elf-probe\0"
directory = struct.pack("<III", len(name), len(elf), 4096) + name
directory += bytes(-len(directory) % 4)
bootfs = (struct.pack("<4I", 0xA56D3FF9, len(directory), 0, 0) + directory).ljust(4096, b"\0") + elf
bootfs += bytes(-len(bootfs) % 4096)
header = struct.Struct("<8I")
magic = 0xB5781729
item = header.pack(0x42534642, len(bootfs), len(bootfs), 0x30000, 0, 0, magic, 0)
item = item[:-4] + struct.pack("<I", zlib.crc32(bootfs, zlib.crc32(item)))
container = header.pack(0x544F4F42, len(item) + len(bootfs), 0x868CF7E6, 0x10000, 0, 0, magic, 0x4A87E8D6)
Path(sys.argv[2]).write_bytes(container + item + bootfs)
