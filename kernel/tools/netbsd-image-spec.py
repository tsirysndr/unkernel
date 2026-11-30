#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
#
# The makefs(8) spec of a NetBSD root staged in DIR (kernel/netbsd.sh image):
# every path in DIR, with owner, group and mode from the sets' own mtree
# lists (DIR/etc/mtree/set.*; tar without root cannot keep them), defaults
# for what they do not list, and /dev with this kernel's device majors
# (NetBSD's MAKEDEV is generated for evbarm's, which differ).
#
#   netbsd-image-spec.py DIR > spec

import glob
import os
import re
import stat
import sys

root = sys.argv[1]
DROP = {"size", "sha256", "md5", "rmd160", "sha1", "sha384", "sha512", "tags", "time", "cksum"}


def unvis(s):
    return re.sub(r"\\([0-7]{3})", lambda m: chr(int(m.group(1), 8)), s)


def vis(s):
    return "".join(c if re.match(r"[A-Za-z0-9._+,/@~:%=-]", c) else "\\%03o" % ord(c) for c in s)


listed = {}
for f in sorted(glob.glob(os.path.join(root, "etc/mtree/set.*"))):
    for line in open(f, encoding="latin-1"):
        line = line.strip()
        if not line or line.startswith("#") or line.startswith("/"):
            continue
        name, *kv = line.split()
        listed[unvis(name)] = [x for x in kv if x.split("=", 1)[0] not in DROP]

out = ["/set uid=0 gid=0", ". type=dir uname=root gname=wheel mode=0755"]
for dp, dns, fns in os.walk(root):
    dns.sort()
    for n in sorted(dns + fns):
        p = os.path.join(dp, n)
        r = "./" + os.path.relpath(p, root)
        st = os.lstat(p)
        if r in listed:
            kv = listed[r]
        elif stat.S_ISLNK(st.st_mode):
            kv = ["type=link", "uname=root", "gname=wheel", "mode=0755", "link=" + vis(os.readlink(p))]
        elif stat.S_ISDIR(st.st_mode):
            kv = ["type=dir", "uname=root", "gname=wheel", "mode=%04o" % (st.st_mode & 0o7777)]
        else:
            kv = ["type=file", "uname=root", "gname=wheel", "mode=%04o" % (st.st_mode & 0o7777)]
        out.append(vis(r) + " " + " ".join(kv))

# /dev: this kernel's majors (sys/arch/wasm/compile/GENERIC/devsw.c).
def dev(name, kind, major, minor, mode, group="wheel"):
    t = "char" if kind == "c" else "block"
    out.append(f"./dev/{name} type={t} uname=root gname={group} mode={mode} device=netbsd,{major},{minor}")

dev("console", "c", 240, 0, "0600")
dev("constty", "c", 240, 1, "0600")
dev("tty", "c", 241, 0, "0666")
dev("mem", "c", 242, 0, "0640", "kmem")
dev("kmem", "c", 242, 1, "0640", "kmem")
dev("null", "c", 242, 2, "0666")
dev("zero", "c", 242, 12, "0666")
dev("drum", "c", 243, 0, "0640", "kmem")
dev("klog", "c", 246, 0, "0600")
for i, n in enumerate(["stdin", "stdout", "stderr"]):
    dev(n, "c", 247, i, "0666")
for i in range(10):
    dev(f"fd/{i}", "c", 247, i, "0666")
dev("random", "c", 248, 0, "0444")
dev("urandom", "c", 248, 1, "0644")
dev("clockctl", "c", 249, 0, "0660", "wheel")
dev("ksyms", "c", 251, 0, "0440", "kmem")
dev("bpf", "c", 11, 0, "0600")
dev("ptmx", "c", 165, 0, "0666")
dev("ptm", "c", 165, 1, "0666")
dev("putter", "c", 178, 0, "0600")
out.append("./dev/puffs type=link uname=root gname=wheel mode=0777 link=putter")
dev("cpuctl", "c", 188, 0, "0666")
parts = "abcdefghijklmnop"			# MAXPARTITIONS 16
for unit in range(4):
    for i, p in enumerate(parts):
        dev(f"ld{unit}{p}", "b", 303, unit * 16 + i, "0640", "operator")
        dev(f"rld{unit}{p}", "c", 303, unit * 16 + i, "0640", "operator")
for i, p in enumerate(parts[:4]):
    dev(f"md0{p}", "b", 302, i, "0640", "operator")
    dev(f"rmd0{p}", "c", 302, i, "0640", "operator")
for i in range(8):
    dev(f"dk{i}", "b", 168, i, "0640", "operator")
    dev(f"rdk{i}", "c", 168, i, "0640", "operator")

print("\n".join(out))
