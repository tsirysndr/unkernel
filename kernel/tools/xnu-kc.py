#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Pack kexts from a kernel collection for the XNU guest's kext bridge.

macOS on Apple silicon boots a kernel collection (MH_FILESET): the kernel
and its boot kexts, prelinked at fixed addresses. The guest's kernel is its
own build of the same XNU, so the kexts' references into Apple's kernel
(direct branches, GOT entries, vtables, data) are bound to its symbols by
name instead. This makes one file (kwkc) that bsd/dev/wasm/kw_kc.c loads:

  - an image of the chosen kexts' segments, each moved by a whole number of
    pages so that page offsets are kept: one kext's segments are tens of
    MiB apart in a collection. ADRP instructions that reach another of the
    kext's segments are rewritten; nothing else in the code moves.
  - its pointers: chained fixups to the kext's own segments become image
    offsets to rebase; those to other images become binds by name (the
    kernel's symbols, with the aliases of XNU's config/*.exports applied).
  - a stub slot per imported function: branches out of a kext go to its
    slot, which the bridge leaves unmapped, so that a call there faults and
    names the function to call.
  - each kext's info dictionary (its Info.plist, as prelinked), its
    kmod_info, static initialisers and kalloc_type views.
  - the kexts' exported symbols, so the kernel can use their classes.

KC is the collection as a Mach-O, or the kernelcache file of a Preboot
volume (IMG4 or IM4P, LZFSE: decompressed with macOS's compression_tool).

usage: xnu-kc.py KC XNU_CONFIG_DIR OUT.kwkc BUNDLE_ID...
       xnu-kc.py --version KC    (print the kernel's version string)
"""
import bisect
import os
import plistlib
import re
import struct
import subprocess
import sys
import tempfile

LC_SEGMENT_64, LC_SYMTAB, LC_FILESET_ENTRY = 0x19, 0x2, 0x80000035
LC_DYLD_CHAINED_FIXUPS = 0x80000034
PAGE = 0x1000
MAGIC = b"KWKC"
VERSION = 2


class MachO:
    def __init__(self, data, off=0):
        self.d, self.off = data, off
        magic, _cpu, _sub, self.ftype, ncmds = struct.unpack_from("<IiiII", data, off)
        if magic != 0xFEEDFACF:
            sys.exit(f"not a 64-bit Mach-O at {off:#x}")
        self.cmds = []
        p = off + 32
        for _ in range(ncmds):
            cmd, sz = struct.unpack_from("<II", data, p)
            self.cmds.append((cmd, p, sz))
            p += sz

    def segments(self):
        out = []
        for cmd, p, _ in self.cmds:
            if cmd != LC_SEGMENT_64:
                continue
            name = self.d[p + 8:p + 24].rstrip(b"\0").decode()
            vm, vms, fo, fs, _maxp, initp, ns, _fl = struct.unpack_from("<QQQQiiII", self.d, p + 24)
            secs = {}
            for i in range(ns):
                q = p + 72 + 80 * i
                sn = self.d[q:q + 16].rstrip(b"\0").decode()
                addr, size = struct.unpack_from("<QQ", self.d, q + 32)
                secs[sn] = (addr, size)
            out.append(dict(name=name, vm=vm, size=vms, fo=fo, fsize=fs, prot=initp, secs=secs))
        return out

    def entries(self):
        for cmd, p, _ in self.cmds:
            if cmd == LC_FILESET_ENTRY:
                vm, fo, noff = struct.unpack_from("<QQI", self.d, p + 8)
                name = self.d[p + noff:self.d.index(b"\0", p + noff)].decode()
                yield name, vm, fo

    def symbols(self):
        for cmd, p, _ in self.cmds:
            if cmd != LC_SYMTAB:
                continue
            symoff, nsyms, stroff, _ = struct.unpack_from("<IIII", self.d, p + 8)
            for i in range(nsyms):
                sx, ty, _sect, _desc, val = struct.unpack_from("<IBBHQ", self.d, symoff + 16 * i)
                e = self.d.index(b"\0", stroff + sx)
                yield self.d[stroff + sx:e].decode("latin1"), ty, val

    def chained(self):
        """(file offset, raw value) of every chained fixup (format 8, rebases only)."""
        d = self.d
        segs = self.segments()
        for cmd, p, _ in self.cmds:
            if cmd != LC_DYLD_CHAINED_FIXUPS:
                continue
            dataoff = struct.unpack_from("<I", d, p + 8)[0]
            _ver, starts, _imp, _sym, nimp = struct.unpack_from("<IIIII", d, dataoff)
            if nimp:
                sys.exit("kernel collection with chained binds")
            nseg = struct.unpack_from("<I", d, dataoff + starts)[0]
            for i in range(nseg):
                so = struct.unpack_from("<I", d, dataoff + starts + 4 + 4 * i)[0]
                if not so:
                    continue
                b = dataoff + starts + so
                _size, page_size, fmt, _seg_off, _maxp, npages = struct.unpack_from("<IHHQIH", d, b)
                if fmt != 8:
                    sys.exit(f"pointer format {fmt} (only DYLD_CHAINED_PTR_64_KERNEL_CACHE)")
                for pg in range(npages):
                    st = struct.unpack_from("<H", d, b + 22 + 2 * pg)[0]
                    if st == 0xFFFF:
                        continue
                    off = segs[i]["fo"] + pg * page_size + st
                    while True:
                        v = struct.unpack_from("<Q", d, off)[0]
                        yield off, v
                        nxt = (v >> 51) & 0xFFF
                        if not nxt:
                            break
                        off += nxt * 4


def aliases(config):
    """Apple's KPI aliases (config/*.exports "alias:target"), without underscores."""
    out = {}
    for f in os.listdir(config):
        if not f.endswith(".exports"):
            continue
        for line in open(os.path.join(config, f)):
            line = line.split("#")[0].strip()
            if ":" in line:
                a, t = (x.strip() for x in line.split(":", 1))
                out[a[1:] if a.startswith("_") else a] = t[1:] if t.startswith("_") else t
    return out


def der_payload(d):
    """The payload of an IMG4 or IM4P (DER) file: IM4P's fourth element."""
    def hdr(p):
        t, n = d[p], d[p + 1]
        p += 2
        if n & 0x80:
            k = n & 0x7F
            n = int.from_bytes(d[p:p + k], "big")
            p += k
        return t, n, p

    def seq(p):
        t, n, p = hdr(p)
        if t != 0x30:
            sys.exit("not a DER sequence")
        out, end = [], p + n
        while p < end:
            t, n, q = hdr(p)
            out.append((p, t, q, n))
            p = q + n
        return out

    items = seq(0)
    tag = d[items[0][2]:items[0][2] + items[0][3]]
    if tag == b"IMG4":
        items = seq(items[1][0])
        tag = d[items[0][2]:items[0][2] + items[0][3]]
    if tag != b"IM4P":
        sys.exit(f"not an IM4P ({tag!r})")
    _p, _t, q, n = items[3]
    return d[q:q + n]


def load_kc(path):
    d = open(path, "rb").read()
    if d[:4] == b"\xcf\xfa\xed\xfe":
        return bytearray(d)
    payload = der_payload(d)
    if payload[:4] != b"bvx2":
        sys.exit("kernelcache payload is not LZFSE")
    with tempfile.TemporaryDirectory() as t:
        src, dst = t + "/kc.lzfse", t + "/kc.macho"
        open(src, "wb").write(payload)
        subprocess.run(["compression_tool", "-decode", "-a", "lzfse", "-i", src, "-o", dst], check=True)
        return bytearray(open(dst, "rb").read())


def main():
    if sys.argv[1] == "--version":
        d = load_kc(sys.argv[2])
        i = d.find(b"Darwin Kernel Version")
        print(d[i:d.index(b"\0", i)].decode() if i >= 0 else "?")
        return
    kcpath, config, outpath = sys.argv[1:4]
    want = sys.argv[4:]
    d = load_kc(kcpath)
    top = MachO(d)
    kc_base = top.segments()[0]["vm"]
    alias = aliases(config)

    info = {}
    for s in top.segments():
        if s["name"] == "__PRELINK_INFO":
            raw = bytes(d[s["fo"]:s["fo"] + s["fsize"]]).rstrip(b"\0")
            raw = re.sub(rb' (ID|IDREF|size)="[^"]*"', b"", raw)
            raw = re.sub(rb"<integer>0x([0-9a-fA-F]+)</integer>", lambda m: b"<integer>%d</integer>" % int(m[1], 16), raw)
            for k in plistlib.loads(raw)["_PrelinkInfoDictionary"]:
                info[k.get("CFBundleIdentifier")] = k

    ents = {name: MachO(d, fo) for name, _vm, fo in top.entries()}
    missing = [w for w in want if w not in ents]
    if missing:
        sys.exit(f"not in the collection: {', '.join(missing)}")

    # Every segment of every image, for "what is at this address".
    ranges = []
    for name, m in ents.items():
        for s in m.segments():
            if s["size"] and s["name"] != "__LINKEDIT":
                ranges.append((s["vm"], s["vm"] + s["size"], name, s))
    ranges.sort(key=lambda r: r[0])
    starts = [r[0] for r in ranges]

    def where(a):
        i = bisect.bisect_right(starts, a) - 1
        if i >= 0 and ranges[i][0] <= a < ranges[i][1]:
            return ranges[i]
        return None

    # Exported symbols of the images not loaded: what binds resolve to.
    symat = {}
    for name, m in ents.items():
        if name in want:
            continue
        for sname, ty, val in m.symbols():
            if ty & 0xE == 0xE and ty & 1 and val:
                symat.setdefault(val, sname)
    symaddrs = sorted(symat)

    def ourname(apple):
        n = apple[1:] if apple.startswith("_") else apple
        return alias.get(n, n)

    def symbol_for(t):
        """(our name, addend) of the exported symbol at or below t."""
        i = bisect.bisect_right(symaddrs, t) - 1
        if i < 0:
            return None
        return ourname(symat[symaddrs[i]]), t - symaddrs[i]

    # Layout: each kext's segments in order, page offsets kept.
    image_size = 0
    placed = []   # (kext, segment, new offset)
    for k in want:
        for s in ents[k].segments():
            if s["name"] == "__LINKEDIT" or not s["size"]:
                continue
            image_size = (image_size + PAGE - 1) // PAGE * PAGE
            new = image_size + (s["vm"] & (PAGE - 1))
            placed.append((k, s, new))
            image_size = new + s["size"]
    image_size = (image_size + PAGE - 1) // PAGE * PAGE

    def delta_of(a):
        for k, s, new in placed:
            if s["vm"] <= a < s["vm"] + s["size"]:
                return k, new - s["vm"]
        return None

    image = bytearray(image_size)
    for k, s, new in placed:
        image[new:new + s["fsize"]] = d[s["fo"]:s["fo"] + s["fsize"]]

    strtab = bytearray(b"\0")
    strs = {}

    def strref(sv):
        if sv not in strs:
            strs[sv] = len(strtab)
            strtab.extend(sv.encode() + b"\0")
        return strs[sv]

    # Imported functions: one 4-byte stub slot each, after the image.
    imports = {}

    def stub_for(name):
        if name not in imports:
            imports[name] = len(imports)
        return imports[name]

    # Code: branches out of the kext and ADRPs across its segments, and the
    # kexts' own packed pointers (a size in bits 48-55 of a kernel address,
    # APFS): "orr x, x, #0xff<<48" makes the address canonical on arm64,
    # "and x, x, #~(0xff<<48)" does here, where kernel addresses are small.
    code_patches = []   # (image offset, kext, target name) for branches to stubs
    skipped = cross = packed = 0
    for k, s, new in placed:
        if s["name"] != "__TEXT_EXEC":
            continue
        base = new - s["vm"]
        for i in range(0, s["fsize"], 4):
            pc = s["vm"] + i
            insn = struct.unpack_from("<I", image, new + i)[0]
            if insn & 0x7C000000 == 0x14000000:          # B, BL
                imm = insn & 0x3FFFFFF
                if imm & 0x2000000:
                    imm -= 0x4000000
                t = pc + imm * 4
                dl = delta_of(t)
                if dl and dl[0] == k:
                    continue
                if dl:
                    # Into another of the kexts packed: where it went.
                    rel = (t + dl[1] - (pc + base)) >> 2
                    if not -(1 << 25) <= rel < (1 << 25):
                        sys.exit(f"{k}: branch at {pc:#x} out of range after the move")
                    struct.pack_into("<I", image, new + i, (insn & 0xFC000000) | (rel & 0x3FFFFFF))
                    cross += 1
                    continue
                w = where(t)
                if t not in symat or not w or w[3]["name"] != "__TEXT_EXEC":
                    # Not a call out: data in the code (constants), or a
                    # word that only decodes as a branch.
                    skipped += 1
                    continue
                code_patches.append((new + i, insn, ourname(symat[t])))
            elif insn & 0xFFFFFC00 == 0xB2501C00:        # ORR Xd, Xn, #0xff<<48
                struct.pack_into("<I", image, new + i, 0x9248DC00 | (insn & 0x3FF))
                packed += 1
            elif insn & 0x9F000000 == 0x90000000:        # ADRP
                imm = ((insn >> 29) & 3) | (((insn >> 5) & 0x7FFFF) << 2)
                if imm & 0x100000:
                    imm -= 0x200000
                t = (pc & ~(PAGE - 1)) + (imm << 12)
                # The segment of this kext that has bytes in page t.
                dt = None
                for k2, s2, new2 in placed:
                    if k2 == k and s2["vm"] < t + PAGE and t < s2["vm"] + s2["size"]:
                        dt = new2 - s2["vm"]
                        break
                if dt is None:
                    continue   # not ours: data that only looks like ADRP
                npc = pc + base
                nt = t + dt
                nimm = ((nt & ~(PAGE - 1)) - (npc & ~(PAGE - 1))) >> 12
                if not -(1 << 20) <= nimm < (1 << 20):
                    sys.exit(f"{k}: ADRP at {pc:#x} out of range after the move")
                nimm &= 0x1FFFFF
                insn = (insn & 0x9F00001F) | ((nimm & 3) << 29) | ((nimm >> 2) << 5)
                struct.pack_into("<I", image, new + i, insn)

    # Pointers.
    rebases, binds = [], []
    fo2 = sorted((s["fo"], s["fo"] + s["fsize"], k, s, new) for k, s, new in placed)
    fstarts = [x[0] for x in fo2]
    for off, v in top.chained():
        i = bisect.bisect_right(fstarts, off) - 1
        if i < 0 or not (fo2[i][0] <= off < fo2[i][1]):
            continue
        _f0, _f1, k, s, new = fo2[i]
        slot = new + off - s["fo"]
        t = kc_base + (v & 0x3FFFFFFF)
        dl = delta_of(t)
        if dl and dl[0] == k:
            struct.pack_into("<Q", image, slot, t + dl[1])
            rebases.append(slot)
            continue
        if dl:
            # Another kext of ours: an image offset too.
            struct.pack_into("<Q", image, slot, t + dl[1])
            rebases.append(slot)
            continue
        sym = symbol_for(t)
        w = where(t)
        if sym is None or w is None:
            sys.exit(f"{k}: pointer at {slot:#x} to {t:#x}: nothing there")
        func = w[3]["name"].startswith("__TEXT_EXEC") and sym[1] == 0
        struct.pack_into("<Q", image, slot, 0)
        binds.append((slot, strref(sym[0]), sym[1], 1 if func else 0))
        if func:
            stub_for(sym[0])

    # Each kext's own Mach-O header (at the start of its __TEXT): segment and
    # section addresses as they are now, for code that finds its segments
    # from it (corecrypto's integrity test).
    for k in want:
        hdr = next(new for kk, s, new in placed if kk == k and s["name"] == "__TEXT")
        moved = {s["name"]: (s, new) for kk, s, new in placed if kk == k}
        ncmds = struct.unpack_from("<I", image, hdr + 16)[0]
        p = hdr + 32
        for _ in range(ncmds):
            cmd, sz = struct.unpack_from("<II", image, p)
            if cmd == LC_SEGMENT_64:
                name = image[p + 8:p + 24].rstrip(b"\0").decode()
                nsect = struct.unpack_from("<I", image, p + 64)[0]
                if name in moved:
                    seg, new = moved[name]
                    delta = new - seg["vm"]
                    struct.pack_into("<Q", image, p + 24, seg["vm"] + delta)
                    rebases.append(p + 24)
                    for i in range(nsect):
                        q = p + 72 + 80 * i
                        addr = struct.unpack_from("<Q", image, q + 32)[0]
                        struct.pack_into("<Q", image, q + 32, addr + delta)
                        rebases.append(q + 32)
            p += sz

    for _off, _insn, name in code_patches:
        stub_for(name)
    stub_base = image_size
    image_size += (len(imports) * 4 + PAGE - 1) // PAGE * PAGE
    image.extend(bytearray(image_size - len(image)))
    for off, insn, name in code_patches:
        t = stub_base + 4 * imports[name]
        rel = (t - off) >> 2
        if not -(1 << 25) <= rel < (1 << 25):
            sys.exit("branch to a stub out of range")
        struct.pack_into("<I", image, off, (insn & 0xFC000000) | (rel & 0x3FFFFFF))

    # The packed kexts' exported symbols (functions and data), for the kernel
    # to use their classes and functions by name.
    exports = []
    for k in want:
        for sname, ty, val in ents[k].symbols():
            if ty & 0xE == 0xE and ty & 1 and val:
                dl = delta_of(val)
                if dl and dl[0] == k:
                    exports.append((strref(ourname(sname)), val + dl[1]))

    # Kexts.
    kexts = []
    blobs = bytearray()
    for k in want:
        segs = [(s, new) for kk, s, new in placed if kk == k]
        kd = info.get(k)
        if kd is None:
            sys.exit(f"{k}: no prelink info")

        def img(a):
            dl = delta_of(a)
            if not dl or dl[0] != k:
                sys.exit(f"{k}: {a:#x} is not in the kext")
            return a + dl[1]

        def sect(segname, sectname):
            for s, new in segs:
                if s["name"] == segname and sectname in s["secs"]:
                    a, z = s["secs"][sectname]
                    return img(a), z
            return 0, 0

        kmod = img(kd["_PrelinkKmodInfo"] & (1 << 64) - 1) if kd.get("_PrelinkKmodInfo") else 0
        mi, miz = sect("__DATA_CONST", "__mod_init_func")
        mt, mtz = sect("__DATA_CONST", "__mod_term_func")
        kt, ktz = sect("__DATA_CONST", "__kalloc_type")
        kv, kvz = sect("__DATA_CONST", "__kalloc_var")
        clean = {kk: vv for kk, vv in kd.items() if not kk.startswith("_Prelink")}
        plist = plistlib.dumps(clean, fmt=plistlib.FMT_XML)
        segrec = bytearray()
        for s, new in segs:
            prot = s["prot"]
            segrec += struct.pack("<III16s", new, s["size"], prot, s["name"].encode())
        kexts.append(dict(name=strref(k), plist=len(blobs), plist_len=len(plist), kmod=kmod,
                          mi=mi, nmi=miz // 8, mt=mt, nmt=mtz // 8, kt=kt, ktz=ktz, kv=kv, kvz=kvz,
                          segs=segrec, nseg=len(segs)))
        blobs += plist + b"\0"
        while len(blobs) % 8:
            blobs += b"\0"

    # The file.
    HDR = 72
    out = bytearray(HDR)
    def put(b):
        while len(out) % 8:
            out.append(0)
        o = len(out)
        out.extend(b)
        return o
    reb_off = put(b"".join(struct.pack("<I", r) for r in rebases))
    bind_off = put(b"".join(struct.pack("<IIqII", s, n, a, f, 0) for s, n, a, f in binds))
    imp = sorted(imports.items(), key=lambda x: x[1])
    imp_off = put(b"".join(struct.pack("<II", strref(n), stub_base + 4 * i) for n, i in imp))
    exp_off = put(b"".join(struct.pack("<II", n, a) for n, a in exports))
    segs_off = []
    for kx in kexts:
        segs_off.append(put(bytes(kx["segs"])))
    blob_off = put(bytes(blobs))
    krec = bytearray()
    for kx, so in zip(kexts, segs_off):
        krec += struct.pack("<16I", kx["name"], blob_off + kx["plist"], kx["plist_len"], kx["kmod"],
                            kx["mi"], kx["nmi"], kx["mt"], kx["nmt"], kx["nseg"], so,
                            kx["kt"], kx["ktz"], kx["kv"], kx["kvz"], 0, 0)
    kext_off = put(bytes(krec))
    str_off = put(bytes(strtab))
    while len(out) % PAGE:
        out.append(0)
    image_off = len(out)
    out.extend(image)
    # A whole number of the kernel's 16 KiB blocks: its reads of the disk
    # are that big and may not run past the end.
    while len(out) % 16384:
        out.append(0)
    struct.pack_into("<4sIQQIIIIIIIIIIII", out, 0, MAGIC, VERSION, image_size, image_off,
                     len(rebases), reb_off, len(binds), bind_off, len(imp), imp_off,
                     len(kexts), kext_off, str_off, len(strtab), len(exports), exp_off)
    open(outpath, "wb").write(out)
    print(f"{outpath}: {len(want)} kexts, image {image_size >> 10} KiB, {len(rebases)} rebases, "
          f"{len(binds)} binds, {len(imports)} imports, {len(exports)} exports, {len(code_patches)} calls out "
          f"({cross} between them, {skipped} branch-like words left, "
          f"{packed} packed-pointer decodes)")


main()
