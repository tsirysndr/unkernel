#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Add an arm64 Debian remote_bundle and serial login to the F25 Workbench ZBI."""
from collections import defaultdict
import io
import hashlib
import os
from pathlib import Path
import runpy
import secrets
import struct
import subprocess
import sys
import tarfile
import tempfile

HERE = Path(__file__).resolve().parent
compressed_item = runpy.run_path(str(HERE.parent / "workbench-image.py"))["compressed_item"]
PAGE = 4096
BLOCK = 8192


def align(n, size):
    return (n + size - 1) & -size


def word(value):
    return struct.pack("<Q", value)


def string(value):
    return word(len(value)) + value


def merkle(data):
    def digest(offset, block):
        padded = block.ljust(BLOCK, b"\0") if block else block
        return hashlib.sha256(struct.pack("<QI", offset, len(block)) + padded).digest()

    hashes = b"".join(digest(i, data[i:i + BLOCK]) for i in range(0, len(data), BLOCK))
    if not hashes:
        hashes = digest(0, b"")
    level = 0
    while len(hashes) > 32:
        level += 1
        hashes = b"".join(digest(i | level, hashes[i:i + BLOCK].ljust(BLOCK, b"\0"))
                          for i in range(0, len(hashes), BLOCK))
    return hashes.hex()


def add_blob(files, data):
    key = merkle(data)
    files["blob/" + key] = data
    return key


def far(files):
    names = bytearray()
    directory = bytearray()
    contents = bytearray()
    names_offset = 64 + 32 * len(files)
    names_size = align(sum(len(key) for key in files), 8)
    start = align(names_offset + names_size, PAGE)
    for key, data in sorted(files.items()):
        directory.extend(struct.pack("<IHHQQQ", len(names), len(key), 0,
                                     start + len(contents), len(data), 0))
        names.extend(key.encode())
        contents.extend(data)
        contents.extend(bytes(-len(contents) % PAGE))
    header = struct.pack("<8sQ8sQQ8sQQ", bytes.fromhex("c8bf0b48adabc511"), 48,
                         b"DIR-----", 64, len(directory), b"DIRNAMES", names_offset, names_size)
    return (header + directory + names).ljust(start, b"\0") + contents


def accounts(out):
    # Keep the operator password across rebuilds, including older two-user files.
    path = out / "login-passwords"
    if not path.exists():
        with tempfile.NamedTemporaryFile(mode="w", dir=out, delete=False) as tmp:
            print("operator", secrets.token_urlsafe(16), file=tmp)
        try:
            os.link(tmp.name, path)
        except FileExistsError:
            pass
        finally:
            os.unlink(tmp.name)
    additions = defaultdict(bytes)
    additions["etc/bash.bashrc"] = b"""
if [[ $- == *i* && -t 0 && -t 1 ]]; then
    command -v eza >/dev/null 2>&1 && alias ls='eza -l'
    export LANG=${LANG:-C.UTF-8}
    eval "$(atuin init bash)"
    eval "$(zoxide init bash)"
    . /etc/profile.d/kw-zz-suggestions.sh
fi
"""
    records = dict(line.split() for line in path.read_text().splitlines())
    operator_password = records["operator"]
    operator_hash = subprocess.check_output(["openssl", "passwd", "-6", "-stdin"],
                                            input=operator_password.encode() + b"\n").strip().decode()
    for uid, (name, digest) in enumerate((("debian", ""), ("operator", operator_hash)), 1000):
        additions["etc/passwd"] += f"{name}:x:{uid}:{uid}::/home/{name}:/bin/bash\n".encode()
        additions["etc/shadow"] += f"{name}:{digest}:20000:0::7:::\n".encode()
        additions["etc/group"] += f"{name}:x:{uid}:\n".encode()
    return additions


def debian_package(files, rootfs, additions, busybox, tools):
    nodes, ids, links, contents = {}, {}, {}, {}
    children = defaultdict(dict)
    with tarfile.open(rootfs, "r|gz") as archive:
        for member in archive:
            name = member.name.removeprefix("./")
            name = "" if name == "." else name
            if member.islnk():
                links[name] = member.linkname.removeprefix("./")
                continue
            inode = len(nodes) + 2
            ids[name] = inode
            value = b""
            if member.isfile():
                kind, mode = 1, 0o100000
                data = archive.extractfile(member).read() + additions.get(name, b"")
                if name == "etc/group":
                    data = data.replace(b"sudo:x:27:\n", b"sudo:x:27:debian,operator\n")
                if name == "etc/gshadow":
                    data = data.replace(b"sudo:*::\n", b"sudo:*::debian,operator\n")
                contents[f"data/system/{inode}"] = add_blob(files, data)
            elif member.isdir():
                kind, mode = 0, 0o040000
            elif member.issym():
                kind, mode = 2, 0o120000
                value = string(member.linkname.encode())
            else:
                raise ValueError(f"unsupported tar entry {name}")
            nodes[inode] = (kind, value, mode | member.mode, member.uid, member.gid)
    if ids[""] != 2:
        raise ValueError("the remote bundle requires inode 2 for its root")
    inode = len(nodes) + 2
    ids["usr/lib/busybox"] = inode
    nodes[inode] = (1, b"", 0o100755, 0, 0)
    payload = subprocess.check_output(["ar", "p", busybox, "data.tar.xz"])
    with tarfile.open(fileobj=io.BytesIO(payload), mode="r:xz") as archive:
        contents[f"data/system/{inode}"] = add_blob(files, archive.extractfile("./usr/bin/busybox").read())
    inode = len(nodes) + 2
    ids["usr/lib/starnix-console-login"] = inode
    nodes[inode] = (1, b"", 0o100755, 0, 0)
    contents[f"data/system/{inode}"] = add_blob(files, (HERE / "console-login.pl").read_bytes())
    inode = len(nodes) + 2
    ids["usr/lib/unkernel-monitor.sh"] = inode
    nodes[inode] = (1, b"", 0o100444, 0, 0)
    contents[f"data/system/{inode}"] = add_blob(files, (HERE.parents[2] / "native/crates/api/src/monitor.sh").read_bytes())
    # Debian is the passwordless local console administrator.
    inode = len(nodes) + 2
    ids["etc/sudoers.d/console"] = inode
    nodes[inode] = (1, b"", 0o100440, 0, 0)
    contents[f"data/system/{inode}"] = add_blob(files, b"debian ALL=(ALL:ALL) NOPASSWD: ALL\n")
    for name, target in links.items():
        ids[name] = ids[target]
    # Add the release binaries directly to the remote bundle. Copying them
    # through the dpkg VM would hold multiple copies in its initramfs.
    for tool in sorted(tools.iterdir()):
        name = "usr/local/bin/" + tool.name
        if name in ids or name in links:
            raise ValueError(f"duplicate guest tool: {name}")
        inode = len(nodes) + 2
        ids[name] = inode
        if tool.is_symlink():
            nodes[inode] = (2, string(os.readlink(tool).encode()), 0o120777, 0, 0)
        else:
            nodes[inode] = (1, b"", 0o100755, 0, 0)
            contents[f"data/system/{inode}"] = add_blob(files, tool.read_bytes())
    for path, inode in ids.items():
        if path:
            parent, _, name = path.rpartition("/")
            children[ids[parent]][name] = inode

    # F25's ext4_metadata bincode schema (inode -> node, including child names).
    metadata = bytearray(word(len(nodes)))
    for inode, (kind, value, mode, uid, gid) in nodes.items():
        if kind == 0:
            entries = sorted(children[inode].items())
            value = word(len(entries)) + b"".join(string(k.encode()) + word(v) for k, v in entries)
        metadata.extend(word(inode) + struct.pack("<I", kind) + value + struct.pack("<HHHQ", mode, uid, gid, 0))
    contents["data/system/metadata.v1"] = add_blob(files, metadata)
    manifest = far({
        "meta/contents": "".join(f"{k}={v}\n" for k, v in sorted(contents.items())).encode(),
        # Built with the pinned F25 SDK: cmc compile debian.cml --output debian.cm.
        "meta/debian.cm": (HERE / "debian.cm").read_bytes(),
        "meta/fuchsia.abi/abi-revision": bytes.fromhex("9c470b00b69001ff"),
        "meta/package": b'{"name":"debian","version":"0"}',
    })
    return add_blob(files, manifest)


def unpack_bootfs(data):
    files = {}
    pos = 16
    end = pos + struct.unpack_from("<I", data, 4)[0]
    while pos < end:
        length, size, offset = struct.unpack_from("<III", data, pos)
        name = data[pos + 12:pos + 11 + length].decode()
        files[name] = data[offset:offset + size]
        pos += align(12 + length, 4)
    return files


def pack_bootfs(files):
    directory, contents = bytearray(), bytearray()
    start = align(16 + sum(align(13 + len(key), 4) for key in files), PAGE)
    for key, data in sorted(files.items()):
        directory.extend(struct.pack("<III", len(key) + 1, len(data), start + len(contents)))
        directory.extend(key.encode() + b"\0")
        directory.extend(bytes(-len(directory) % 4))
        contents.extend(data)
        contents.extend(bytes(-len(contents) % PAGE))
    return (struct.pack("<IIII", 0xa56d3ff9, len(directory), 0, 0) + directory).ljust(start, b"\0") + contents


def configure_console(files, console):
    # Redirect only console-launcher's serial shell. Keep /boot/bin/sh usable
    # by all other components. Rehash the pinned ELF and its package FAR.
    index = files["data/bootfs_packages"]
    old_far = next(row.split(b"=")[1].decode() for row in index.splitlines()
                   if row.startswith(b"console-launcher/0="))
    old_elf = "b3895dfcb1eeb0ec9faba117a9a2087c949528e5f9a3f9a1501375a65ac55a85"
    elf = files["blob/" + old_elf]
    package = files["blob/" + old_far]
    if elf.count(b"/boot/bin/sh\0") != 1 or package.count(old_elf.encode()) != 1:
        raise ValueError("unexpected console-launcher package")
    new_elf = add_blob(files, elf.replace(b"/boot/bin/sh\0", b"/boot/bin/dc\0"))
    new_far = add_blob(files, package.replace(old_elf.encode(), new_elf.encode()))
    files["bin/dc"] = console
    files["data/bootfs_packages"] = index.replace(old_far.encode(), new_far.encode())


def build(out, rootfs, console, busybox, tools):
    image = (out / "starnix.zbi").read_bytes()
    result = bytearray(image[:32])
    pos = 32
    while pos < len(image):
        kind, length = struct.unpack_from("<4sI", image, pos)
        end = pos + 32 + align(length, 8)
        if kind == b"BFSB":
            data = subprocess.check_output(["zstd", "-dqc"], input=image[pos + 32:pos + 32 + length])
            files = unpack_bootfs(data)
            configure_console(files, console.read_bytes())
            files["config/component_manager"] = without_display(files["config/component_manager"])
            package = debian_package(files, rootfs, accounts(out), busybox, tools)
            files["data/bootfs_packages"] += f"debian/0={package}\n".encode()
            result.extend(compressed_item(kind, pack_bootfs(files)))
        else:
            result.extend(image[pos:end])
        pos = end
    struct.pack_into("<I", result, 4, len(result) - 32)
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        path = Path(tmp) / "debian.zbi"
        path.write_bytes(result)
        os.replace(path, out / path.name)


def without_display(data):
    # Deny Scenic display capabilities on this terminal-only board. Starnix
    # then selects its headless framebuffer path without waiting for a display.
    config = bytearray(data)

    def field(table, ordinal):
        count = struct.unpack_from("<Q", config, table)[0]
        if ordinal > count:
            raise ValueError("missing F25 component policy field")
        payload = table + 16 + 8 * count
        for index in range(ordinal):
            envelope = table + 16 + 8 * index
            size, handles, inline = struct.unpack_from("<IHH", config, envelope)
            if handles:
                raise ValueError("unexpected handles in persistent FIDL")
            if index + 1 == ordinal:
                return envelope, payload, size
            if not inline:
                payload += size

    def vector(count):
        return word(count) + word(2**64 - 1)

    def fidl_string(text):
        value = text.encode()
        return vector(len(value)) + value.ljust(align(len(value), 8), b"\0")

    outer, security, _ = field(8, 3)
    middle, policy, _ = field(security, 2)
    inner, entries, size = field(policy, 1)
    count = struct.unpack_from("<Q", config, entries)[0]
    base = entries + 16 + count * 16
    headers, bodies = bytearray(), bytearray()
    protocols = ("fuchsia.ui.display.singleton.Info", "fuchsia.ui.composition.Allocator",
                 "fuchsia.ui.composition.Flatland")
    for name in protocols:
        # Source moniker, name, protocol, empty target list, self source.
        fields = [fidl_string("/core/ui/scenic"), fidl_string(name),
                  word(3) + word(16) + vector(0), vector(0), word(2) + word(1 << 48)]
        headers.extend(vector(len(fields)))
        bodies.extend(b"".join(word(len(value)) for value in fields) + b"".join(fields))
    for envelope in (outer, middle, inner):
        old = struct.unpack_from("<I", config, envelope)[0]
        struct.pack_into("<I", config, envelope, old + len(headers) + len(bodies))
    struct.pack_into("<Q", config, entries, count + len(protocols))
    config[entries + size:entries + size] = bodies
    config[base:base] = headers
    return config


if __name__ == "__main__":
    build(*(Path(arg) for arg in sys.argv[1:]))
