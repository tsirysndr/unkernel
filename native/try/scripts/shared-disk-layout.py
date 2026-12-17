#!/usr/bin/env python3
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
"""Find identical extents between immutable EROFS disks, even at different offsets."""
import argparse
import hashlib
import json
import mmap
from contextlib import ExitStack
from pathlib import Path

BLOCK = 4096
MIN_RUN = 128 * 1024


def shared(source, target):
    # Index aligned samples of the source. Every long aligned run contains one.
    stride = MIN_RUN // 2
    samples = {}
    for pos in range(0, len(source) - BLOCK + 1, stride):
        sample = source[pos:pos + BLOCK]
        samples.setdefault(hash(sample), pos)
    runs = []
    pos = 0
    while pos + BLOCK <= len(target):
        other = samples.get(hash(target[pos:pos + BLOCK]))
        if other is None or target[pos:pos + BLOCK] != source[other:other + BLOCK]:
            pos += BLOCK
            continue
        left = 0
        previous = runs[-1][0] + runs[-1][2] if runs else 0
        while pos-left >= previous+BLOCK and other-left >= BLOCK and target[pos-left-BLOCK:pos-left] == source[other-left-BLOCK:other-left]:
            left += BLOCK
        end = BLOCK
        while pos+end+BLOCK <= len(target) and other+end+BLOCK <= len(source) and target[pos+end:pos+end+BLOCK] == source[other+end:other+end+BLOCK]:
            end += BLOCK
        if end + left >= MIN_RUN:
            runs.append([pos-left, other-left, end+left])
        pos += end
    return runs


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('images', nargs='+', type=Path)
    args = p.parse_args()
    with ExitStack() as stack:
        images = {}
        for path in args.images:
            fd = stack.enter_context(path.open('rb'))
            data = stack.enter_context(mmap.mmap(fd.fileno(), 0, access=mmap.ACCESS_READ))
            if not path.stem.endswith('-'+hashlib.sha256(data).hexdigest()[:16]):
                raise ValueError(f'Image digest mismatch: {path}')
            images[path.name] = data
        print(json.dumps({target: {"size": len(dst), "sources": {source: shared(src, dst) for source, src in images.items() if source != target}}
                          for target, dst in images.items()}, separators=(',', ':')))


if __name__ == '__main__':
    main()
