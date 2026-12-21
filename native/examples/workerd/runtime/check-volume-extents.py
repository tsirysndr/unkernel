# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Check allocated data after a blank-volume marker on inherited descriptor 3."""
import errno
import os
import sys


def check(offset, size):
    if os.fstat(3).st_size != size:
        return 1
    while offset < size:
        try:
            data = os.lseek(3, offset, os.SEEK_DATA)
        except OSError as error:
            if error.errno == errno.ENXIO:
                return 0
            raise
        end = min(os.lseek(3, data, os.SEEK_HOLE), size)
        if not offset <= data < end:
            return 2
        while data < end:
            block = os.pread(3, min(end - data, 1024 * 1024), data)
            if not block or block.count(0) != len(block):
                return 1
            data += len(block)
        offset = end
    return 0


if __name__ == "__main__":
    try:
        sys.exit(check(int(sys.argv[1]), int(sys.argv[2])))
    except (AttributeError, OSError):
        sys.exit(2)
