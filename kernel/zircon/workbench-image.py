#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Assemble the pinned Starnix Workbench image with a boot-items ramdisk."""
import hashlib
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import zlib

PRODUCT = ("https://storage.googleapis.com/fuchsia-public-artifacts-release/builds/"
           "8725468970692900769/product_bundles/workbench_eng.arm64/system_a/")
BOOT = "43eca4565e99473616d324074d0a8b6d310534dbb5567461b3dcdf4121763c62"
DISK = "ef9235a91a7bf9b31737694160b9715df2f19ef02047b587e81c2a7c43af84bf"
CONFIG = "b3c027d7519411d08dc3e075f3126b0dbf8d6874ac98793a47097af955176fba"


def fetch(directory, filename, url, size, expected):
    path = directory / filename
    def valid(candidate):
        return (candidate.is_file() and candidate.stat().st_size == size and
                hashlib.sha256(candidate.read_bytes()).hexdigest() == expected)
    if not valid(path):
        with tempfile.TemporaryDirectory(dir=directory) as tmp:
            download = Path(tmp) / filename
            subprocess.run(["curl", "-fsSL", "--retry", "2", "--max-filesize", str(size),
                            "-o", download, PRODUCT + url], check=True)
            if not valid(download):
                raise ValueError("unexpected digest for " + url)
            os.replace(download, path)
    return path.read_bytes()


def config_merkle(data):
    # The F25 config FAR fits in one level of Fuchsia's 8 KiB hash tree.
    def digest(identity, block):
        key = struct.pack("<QI", identity, len(block))
        return hashlib.sha256(key + block.ljust(8192, b"\0")).digest()
    leaves = b"".join(digest(i, data[i:i + 8192]) for i in range(0, len(data), 8192))
    return digest(1, leaves.ljust(8192, b"\0")).hex()


def configure(far):
    if config_merkle(far) != CONFIG:
        raise ValueError("unexpected config package")
    # The pinned FAR's first directory entry is meta/config.cm. Update its
    # persistent FIDL capability declarations without rebuilding the other packages.
    manifest, size = struct.unpack_from("<QQ", far, 64 + 8)
    cm = bytearray(far[manifest:manifest + size])
    def word(offset):
        return struct.unpack_from("<Q", cm, offset)[0]
    def add(offset, value):
        struct.pack_into("<Q", cm, offset, word(offset) + value)

    # The last occurrences are the declarations after the routing tables.
    flag = cm.rindex(b"fuchsia.fshost.RamdiskImage") + 56
    # Use the serial PTY only. The Workbench default also attaches a shell
    # to the graphical virtual console, whose PTY can disappear on this board.
    disable_virtcon = cm.rindex(b"fuchsia.virtcon.Disable") + 48
    ids = cm.rindex(b"fuchsia.platform.bus.SoftwareDeviceIds") + 72
    names = cm.rindex(b"fuchsia.platform.bus.SoftwareDeviceNames") + 72
    if cm[flag] or cm[disable_virtcon] or word(ids) != 1 or word(names) != 1 or word(ids + 16) != 0x2f:
        raise ValueError("unexpected platform device declarations")
    cm[flag] = 1
    cm[disable_virtcon] = 1
    add(ids, 1)
    struct.pack_into("<I", cm, ids + 20, 0x2d)  # PDEV_DID_RAM_DISK

    # Keep virtual-audio and append a second string header and its 8-byte value.
    growth = 24
    capability_envelope = 24 + (5 - 1) * 8
    vector = 24 + 8 * word(8) + sum(word(i) for i in range(24, capability_envelope, 8))
    count = word(vector)
    table = vector + 16 + count * 16
    for i in range(count):
        envelope = vector + 16 + 16 * i + 8
        if table <= names < table + word(envelope):
            add(envelope, growth)
            break
        table += word(envelope)
    else:
        raise ValueError("missing platform bus capability")
    for envelope in (capability_envelope, table + 24, names - 24, names - 8):
        add(envelope, growth)
    add(names, 1)
    strings = names + 32
    if cm[strings:strings + 16] != b"virtual-audio\0\0\0":
        raise ValueError("unexpected platform device names")
    cm[strings:strings + 16] = struct.pack("<QQ", 8, 2**64 - 1) + cm[strings:strings + 16] + b"ram-disk"
    if any(far[manifest + size:manifest + len(cm)]):
        raise ValueError("no FAR padding for device names")
    far[manifest:manifest + len(cm)] = cm
    struct.pack_into("<Q", far, 64 + 16, len(cm))


def configure_bootfs(fs):
    end = 16 + struct.unpack_from("<I", fs, 4)[0]
    pos = 16
    entries = {}
    while pos < end:
        length, size, offset = struct.unpack_from("<III", fs, pos)
        name = fs[pos + 12:pos + 11 + length].decode()
        step = (12 + length + 3) & ~3
        entries[name] = (offset, size, bytearray(fs[pos:pos + step]))
        pos += step
    offset, size, record = entries.pop("blob/" + CONFIG)
    far = fs[offset:offset + size]
    configure(far)
    fs[offset:offset + size] = far
    new = config_merkle(far)
    record[17:81] = new.encode()
    entries["blob/" + new] = (offset, size, record)
    offset, size, _ = entries["data/bootfs_packages"]
    index = fs[offset:offset + size]
    old = b"config/0=" + CONFIG.encode()
    if index.count(old) != 1:
        raise ValueError("missing config package index entry")
    fs[offset:offset + size] = index.replace(old, b"config/0=" + new.encode())
    fs[16:end] = b"".join(entries[name][2] for name in sorted(entries))


def compressed_item(kind, data):
    packed = subprocess.check_output(["zstd", "-3qc"], input=data)
    head = struct.pack("<4s7I", kind, len(packed), len(data), 0x30001, 0, 0, 0xb5781729, 0)
    crc = zlib.crc32(packed, zlib.crc32(head))
    return head[:-4] + struct.pack("<I", crc) + packed + bytes(-len(packed) % 8)


def build(out):
    zbi = fetch(out, "workbench-f25.zbi", "fuchsia.zbi", 20235760, BOOT)
    disk = fetch(out, "workbench-f25.sparse", "fxfs.sparse.blk", 63524916, DISK)
    # The pinned Android sparse image contains one RAW extent and one DONT_CARE.
    block, count, chunks = struct.unpack_from("<III", disk, 12)
    raw_type, _, raw_blocks, length = struct.unpack_from("<HHII", disk, 28)
    tail_type, _, tail_blocks, tail_len = struct.unpack_from("<HHII", disk, 28 + length)
    if (chunks != 2 or raw_type != 0xcac1 or length != raw_blocks * block + 12 or
            tail_type != 0xcac3 or tail_len != 12 or raw_blocks + tail_blocks != count):
        raise ValueError("unexpected Workbench sparse extents")
    image = bytearray(zbi[:32])
    pos = 32
    while pos < len(zbi):
        kind, length = struct.unpack_from("<4sI", zbi, pos)
        end = pos + 32 + ((length + 7) & ~7)
        if kind == b"BFSB":
            fs = bytearray(subprocess.check_output(["zstd", "-dqc"], input=zbi[pos+32:pos+32+length]))
            configure_bootfs(fs)
            image.extend(compressed_item(kind, fs))
        else:
            image.extend(zbi[pos:end])
        pos = end
    image.extend(compressed_item(b"RDSK", disk[40:40 + raw_blocks * block] + bytes(tail_blocks * block)))
    struct.pack_into("<I", image, 4, len(image) - 32)
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        path = Path(tmp) / "starnix.zbi"
        path.write_bytes(image)
        os.replace(path, out / path.name)


if __name__ == "__main__":
    build(Path(sys.argv[1]))
