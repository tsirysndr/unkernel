#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Convert stopped guest disks between Wasmtime raw files and workerd's SQLite overlay."""
from contextlib import closing
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import struct

BLOCK = 4096
ZERO = bytes(BLOCK)


class Base:
    def __init__(self, path, sparse):
        self.file = path.open("rb")
        self.blocks = None
        with path.open("rb") as stream:
            digest = hashlib.sha256()
            for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(chunk)
            self.digest = digest.hexdigest()
        self.size = path.stat().st_size
        if sparse:
            packed = gzip.decompress(self.file.read())
            magic, self.size, size, count = struct.unpack_from("<8sQII", packed)
            if magic != b"KWSPARS1" or size != BLOCK or len(packed) != 24 + count * (8 + BLOCK):
                raise ValueError("invalid sparse template")
            offset = 24 + 8 * count
            self.blocks = {}
            previous = -1
            for i, (idx,) in enumerate(struct.iter_unpack("<Q", packed[24:offset])):
                if idx <= previous or (idx + 1) * BLOCK > self.size:
                    raise ValueError("invalid sparse template block index")
                start = offset + i * BLOCK
                self.blocks[idx] = packed[start:start + BLOCK]
                previous = idx
        if not self.size or self.size % BLOCK or self.size > (1 << 32) * BLOCK:
            raise ValueError("unsupported disk geometry")

    def read(self, first, count):
        if self.blocks is not None:
            return b"".join(self.blocks.get(i, ZERO) for i in range(first, first + count))
        self.file.seek(first * BLOCK)
        return self.file.read(count * BLOCK)


def export_raw(base, source, output):
    with closing(sqlite3.connect(source.resolve().as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("BEGIN")
        meta = db.execute("SELECT base,bytes FROM disk_meta").fetchone()
        if meta != (base.digest, base.size):
            raise ValueError("immutable base does not match the saved disk")
        with output.open("xb") as out:
            out.truncate(base.size)
            if base.blocks is not None:
                for idx, data in base.blocks.items():
                    out.seek(idx * BLOCK)
                    out.write(data)
            else:
                while chunk := base.file.read(1 << 20):
                    out.write(chunk)
            for idx, data in db.execute("SELECT block,data FROM disk_blocks ORDER BY block"):
                if not 0 <= idx < base.size // BLOCK or len(data) not in (0, BLOCK):
                    raise ValueError("corrupt overlay record")
                out.seek(idx * BLOCK)
                out.write(data or ZERO)
            out.flush()
            os.fsync(out.fileno())


def pack(base, source, output):
    if source.stat().st_size != base.size:
        raise ValueError("disk and base sizes differ")
    output.mkdir(mode=0o700)
    entries = []
    digest = hashlib.sha256()
    payload = bytearray()

    def write_chunk():
        (output / str(len(entries))).write_bytes(payload)
        entries.append(hashlib.sha256(payload).hexdigest())
        payload.clear()

    with source.open("rb") as disk:
        for first in range(0, base.size // BLOCK, 256):
            data = disk.read(256 * BLOCK)
            ref = base.read(first, len(data) // BLOCK)
            digest.update(data)
            if data == ref:
                continue
            for off in range(0, len(data), BLOCK):
                block = data[off:off+BLOCK]
                if block != ref[off:off+BLOCK]:
                    payload.extend(struct.pack("<I", first + off // BLOCK))
                    payload.extend(block)
                    if len(payload) == 256 * (BLOCK + 4):
                        write_chunk()
    if payload:
        write_chunk()
    (output / "disk.json").write_text(json.dumps(dict(base=base.digest, size=base.size,
        hash=digest.hexdigest(), chunks=entries)))


def pack_zbi(source, output):
    output.mkdir(mode=0o700)
    digest = hashlib.sha256()
    chunks = []
    size = 0
    with source.open("rb") as disk:
        while data := disk.read(1 << 20):
            (output / str(len(chunks))).write_bytes(data)
            digest.update(data)
            size += len(data)
            chunks.append(hashlib.sha256(data).hexdigest())
    (output / "disk.json").write_text(json.dumps(dict(format="zbi", size=size,
        hash=digest.hexdigest(), chunks=chunks)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    for action in ("pack", "export", "pack-zbi"):
        cmd = actions.add_parser(action)
        if action != "pack-zbi":
            cmd.add_argument("--template", action="store_true", help="base is a gzip-compressed kwsparse template")
            cmd.add_argument("base", type=Path)
        cmd.add_argument("source", type=Path)
        cmd.add_argument("output", type=Path)
    args = parser.parse_args()
    if args.action == "pack-zbi":
        pack_zbi(args.source, args.output)
    else:
        (export_raw if args.action == "export" else pack)(Base(args.base, args.template), args.source, args.output)
