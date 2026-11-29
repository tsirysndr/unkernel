#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Set owners, groups and modes in an HFS+ volume image, offline.

A volume made and filled on macOS by an unprivileged user (hdiutil create,
cp) has every file owned by that user, and setuid bits cannot be set; the
XNU guest's root (kernel/tools/xnu-rootfs.sh) needs root:wheel and
setuid-root programs. This rewrites the BSD info (owner, group, mode) of
the catalog's file and folder records in place: by default every record
owned by FROM_UID goes to uid 0 / gid 0, and a manifest of
"path uid gid mode" lines (mode in octal, the file type bits are kept)
overrides that per path.

The image is a bare HFS+ volume (no partition map, not journaled, the
catalog in its eight first extents).

usage: hfs-chown.py IMAGE FROM_UID [MANIFEST]
"""
import struct
import sys

S_IFMT = 0o170000


def main():
    image, from_uid = sys.argv[1], int(sys.argv[2])
    manifest = {}
    if len(sys.argv) > 3:
        for line in open(sys.argv[3]):
            f = line.split()
            if len(f) == 4 and not line.startswith("#"):
                manifest[f[0]] = (int(f[1]), int(f[2]), int(f[3], 8))

    with open(image, "r+b") as img:
        img.seek(1024)
        vh = img.read(512)
        sig, version = struct.unpack(">2sH", vh[:4])
        if sig != b"H+":
            sys.exit(f"{image}: not an HFS+ volume ({sig!r})")
        attributes = struct.unpack(">I", vh[4:8])[0]
        if attributes & (1 << 13):
            sys.exit(f"{image}: journaled (make it with -fs HFS+)")
        block_size = struct.unpack(">I", vh[40:44])[0]
        # catalogFile: HFSPlusForkData at 0x110 (logicalSize, clumpSize,
        # totalBlocks, then 8 extents of startBlock, blockCount)
        fork = vh[0x110:0x110 + 80]
        logical, _clump, total = struct.unpack(">QII", fork[:16])
        extents = [struct.unpack(">II", fork[16 + 8 * i:24 + 8 * i]) for i in range(8)]
        if sum(n for _, n in extents) < total:
            sys.exit(f"{image}: the catalog has overflow extents")

        def cat_offset(off):
            """Byte offset in the image of catalog byte off."""
            for start, count in extents:
                if off < count * block_size:
                    return start * block_size + off
                off -= count * block_size
            raise ValueError("past the catalog")

        def read_node(n, size):
            out = bytearray()
            for o in range(0, size, block_size):
                img.seek(cat_offset(n * size + o))
                out += img.read(min(block_size, size - o))
            return out

        def write_node(n, size, data):
            for o in range(0, size, block_size):
                img.seek(cat_offset(n * size + o))
                img.write(data[o:o + min(block_size, size - o)])

        hdr = read_node(0, 512)
        # BTNodeDescriptor (14 bytes), then BTHeaderRec
        first_leaf = struct.unpack(">I", hdr[14 + 10:14 + 14])[0]
        node_size = struct.unpack(">H", hdr[14 + 18:14 + 20])[0]

        # Pass 1: names and parents of every record (folders by folderID),
        # pass 2: the paths and the patch.
        records = []      # (node, offset of record data, parentID, name, id, type)
        names = {}        # folderID -> (parentID, name)
        node = first_leaf
        while node:
            data = read_node(node, node_size)
            flink, _blink, kind, _height, nrecs = struct.unpack(">IIbBH", data[:12])
            if kind != -1:
                sys.exit(f"{image}: catalog node {node} is not a leaf")
            offsets = [struct.unpack(">H", data[node_size - 2 * (i + 1):node_size - 2 * i])[0]
                       for i in range(nrecs)]
            for off in offsets:
                key_len = struct.unpack(">H", data[off:off + 2])[0]
                parent = struct.unpack(">I", data[off + 2:off + 6])[0]
                nlen = struct.unpack(">H", data[off + 6:off + 8])[0]
                name = data[off + 8:off + 8 + 2 * nlen].decode("utf-16-be")
                rec = off + 2 + key_len
                rtype = struct.unpack(">h", data[rec:rec + 2])[0]
                if rtype in (1, 2):  # folder, file
                    rid = struct.unpack(">I", data[rec + 8:rec + 12])[0]
                    records.append((node, rec, parent, name, rid, rtype))
                    if rtype == 1:
                        names[rid] = (parent, name)
            node = flink

        def path_of(parent, name):
            parts = [name]
            while parent in names and parent != 2:
                parent, n = names[parent]
                parts.append(n)
            return "/" + "/".join(reversed(parts))

        changes = {}
        changed = 0
        for node, rec, parent, name, rid, rtype in records:
            path = "/" if rid == 2 else path_of(parent, name)
            changes.setdefault(node, []).append((rec, path))
        for node, recs in changes.items():
            data = read_node(node, node_size)
            dirty = False
            for rec, path in recs:
                # HFSPlusBSDInfo at 32: ownerID, groupID, adminFlags,
                # ownerFlags, fileMode
                uid, gid = struct.unpack(">II", data[rec + 32:rec + 40])
                mode = struct.unpack(">H", data[rec + 42:rec + 44])[0]
                if path in manifest:
                    nuid, ngid, nperm = manifest[path]
                    nmode = (mode & S_IFMT) | (nperm & ~S_IFMT & 0o7777)
                elif uid == from_uid:
                    nuid, ngid, nmode = 0, 0, mode
                else:
                    continue
                if (nuid, ngid, nmode) != (uid, gid, mode):
                    struct.pack_into(">II", data, rec + 32, nuid, ngid)
                    struct.pack_into(">H", data, rec + 42, nmode)
                    dirty = True
                    changed += 1
            if dirty:
                write_node(node, node_size, data)
        print(f"{image}: {changed} of {len(records)} records changed")


main()
