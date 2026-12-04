#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Cross-compile the Zircon kernel components used by the arm64 bootstrap."""
import concurrent.futures
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

src, out = map(Path, sys.argv[1:])
kernel = src / "zircon/kernel"
port = Path(__file__).resolve().parent
cxx = os.environ.get("CXX")
if not cxx and platform.system() == "Darwin":
    llvm = subprocess.check_output(["brew", "--prefix", "llvm@22"], text=True).strip()
    cxx = str(Path(llvm) / "bin/clang++")
bindir = Path(shutil.which(cxx or "clang++")).parent
libcxx = os.environ.get("LIBCXX_INCLUDE")
if not libcxx and platform.system() == "Darwin":
    # F25's ktl configuration uses LLVM 19's libc++ headers.
    libcxx = "/Library/Developer/CommandLineTools/SDKs/MacOSX15.5.sdk/usr/include/c++/v1"
if not libcxx or not (Path(libcxx) / "__config").exists():
    sys.exit("Set LIBCXX_INCLUDE to LLVM 19's libc++ include/c++/v1 directory")

sources = """
arch/wasm64/cpu.cc arch/wasm64/thread.cc arch/wasm64/switch.S top/init.cc top/main.cc top/handoff.cc
kernel/thread.cc kernel/scheduler.cc kernel/event.cc kernel/mutex.cc
kernel/restricted.cc kernel/restricted_state.cc
vm/pmm.cc vm/pmm_arena.cc vm/pmm_node.cc vm/vm_aspace.cc
vm/vm_object_paged.cc vm/vm_address_region.cc
object/channel_dispatcher.cc object/message_packet.cc object/handle.cc object/handle_table.cc
object/buffer_chain.cc object/process_dispatcher.cc object/thread_dispatcher.cc
lib/heap/cmpctmalloc/cmpctmalloc.cc lib/userabi/userboot.cc lib/syscalls/channel.cc lib/syscalls/syscalls.cc lib/userabi/vdso.cc
""".split()
with tempfile.TemporaryDirectory(dir=out) as tmp:
    build = Path(tmp)
    cache = src.parent / "zircon-f25"
    cache.mkdir(exist_ok=True)
    subprocess.run([sys.executable, port / "userboot-files.py", cache, build], check=True)
    subprocess.run(["bash", kernel / "lib/userabi/gen-rodso-code.sh",
                    bindir / "llvm-nm", bindir / "llvm-readelf", build / "userboot-code.h",
                    "USERBOOT", cache / "userboot.elf"], check=True)
    # The KSTR image omits hidden syscall return symbols. Use the matching debug ELF.
    debug = cache / "vdso.debug"
    digest = "7f910b0a681fd0e8d2f4bf4a60cbbf36b64bcc0d57846866f916025cb1ff3ea3"
    if not debug.exists() or hashlib.sha256(debug.read_bytes()).hexdigest() != digest:
        url = ("https://storage.googleapis.com/fuchsia-public-artifacts-release/debug/"
               "14d1aaa0a4b47214b5e4b1f79fc84aba78f305d3.debug")
        download = build / "vdso.debug"
        subprocess.run(["curl", "-fsSL", "--retry", "3", "--max-filesize", "1048576",
                        "-o", download, url], check=True)
        if hashlib.sha256(download.read_bytes()).hexdigest() != digest:
            sys.exit("F25 vDSO symbol file checksum mismatch")
        download.replace(debug)
    userabi = kernel / "lib/userabi"
    header = build / "vdso-code.h"
    subprocess.run(["bash", userabi / "gen-rodso-code.sh", bindir / "llvm-nm",
                    bindir / "llvm-readelf", header, "VDSO", debug], check=True)
    for script, name in [("gen-vdso-valid-sysret.sh", "vdso-valid-sysret.h"),
                         ("gen-sysret-offsets.sh", "sysret-offsets.h")]:
        subprocess.run(["bash", userabi / script, header, build / name], check=True)
    includes = [port.parent.parent / "include", build, out / "syscalls", kernel / "arch/wasm64/include", kernel / "lib/ktl/include",
                kernel / "include", kernel / "lib/libc/include", src / "zircon/system/public",
                src / "zircon/system/private", kernel / "arch/arm64/include"]
    for path in sorted(src.rglob("include")):
        if path in includes or not path.is_dir():
            continue
        if path.is_relative_to(kernel / "arch") or path.is_relative_to(kernel / "lib/arch"):
            continue
        includes.append(path)
    includes.append(kernel / "lib/arch/include")
    flags = ["--target=wasm64-unknown-unknown", "-ffreestanding", "-fno-exceptions", "-fno-rtti",
             "-fno-threadsafe-statics", "-std=c++20", "-nostdinc++", "-Os", "-DLK_DEBUGLEVEL=1",
             "-D_KERNEL=1", "-DSMP_MAX_CPUS=1", "-DMAX_CPUS=1", "-DWITH_FRAME_POINTERS=1",
             "-DJTRACE_TARGET_BUFFER_SIZE=0", "-DMMU_GUEST_SIZE_SHIFT=36",
             "-Wno-gnu-string-literal-operator-template", "-Wno-deprecated-declarations",
             "-Wno-missing-template-arg-list-after-template-kw"]
    flags.extend("-I" + str(p) for p in includes)
    flags += ["-isystem", libcxx, "-idirafter", str(kernel / "lib/ktl/include-after")]

    def compile_one(name):
        obj = build / (name.replace("/", "-") + ".o")
        subprocess.run([cxx or "clang++", *flags, "-c", kernel / name, "-o", obj], check=True)
        return obj

    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        objects = list(pool.map(compile_one, sources))
    archive = build / "libzircon-core.a"
    subprocess.run([bindir / "llvm-ar", "rcs", archive, *objects], check=True)
    archive.replace(out / archive.name)
