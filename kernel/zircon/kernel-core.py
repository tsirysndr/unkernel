#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Cross-compile the Zircon kernel components used by the arm64 bootstrap."""
import concurrent.futures
from counters import assembly as counter_assembly
import hashlib
import os
from pathlib import Path
import platform
import re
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
arch/wasm64/cpu.cc arch/wasm64/aspace.cc arch/wasm64/thread.cc arch/wasm64/switch.S arch/wasm64/user-copy.cc
arch/wasm64/user.cc arch/wasm64/platform.cc arch/wasm64/debugger.cc arch/wasm64/user-loop.S arch/arm64/restricted.cc top/init.cc top/main.cc top/handoff.cc
kernel/thread.cc kernel/scheduler.cc kernel/event.cc kernel/mutex.cc kernel/percpu.cc
kernel/restricted.cc kernel/restricted_state.cc
vm/kstack.cc vm/pmm.cc vm/pmm_arena.cc vm/pmm_node.cc vm/vm_aspace.cc
vm/vm_object_paged.cc vm/vm_address_region.cc
object/channel_dispatcher.cc object/message_packet.cc object/handle.cc object/handle_table.cc
object/buffer_chain.cc object/process_dispatcher.cc object/thread_dispatcher.cc
lib/boot-options/boot-options.cc lib/kconcurrent/chainlock_transaction.cc
lib/page_cache/page_cache.cc lib/topology/system-topology.cc
lib/crypto/prng.cc lib/crypto/global_prng.cc lib/crypto/entropy_pool.cc
lib/crypto/boringssl/zircon-mem.c
../../third_party/boringssl/src/crypto/chacha/chacha.c
../../third_party/boringssl/src/crypto/fipsmodule/sha/sha256.c
../../third_party/lz4/lib/lz4.c
../system/ulib/affine/ratio.cc ../system/ulib/concurrent/copy.cc
../system/ulib/pretty/sizes.cc ../system/ulib/pretty/hexdump.cc
vm/compression.cc vm/lz4_compressor.cc vm/vm_mapping.cc
lib/libc/string/memcpy.c lib/libc/string/memset.c lib/libc/string/strlen.c
lib/libc/string/strcmp.c lib/libc/string/strlcpy.c lib/libc/string/strnlen.c
lib/heap/heap_wrapper.cc lib/heap/cmpctmalloc/cmpctmalloc.cc lib/userabi/userboot.cc lib/syscalls/channel.cc lib/syscalls/syscalls.cc lib/userabi/vdso.cc
""".split()
# Build each pinned machine-independent production source_set, excluding optional
# hypervisor objects until this platform has a guest-physical address space.
for area in ("kernel", "vm", "object"):
    gn = (kernel / area / "BUILD.gn").read_text()
    source_set = re.search(r"\bsources = \[(.*?)\]", gn, re.S).group(1)
    for name in re.findall(r'"([a-z_0-9]+\.cc)"', source_set):
        if name not in ("guest_dispatcher.cc", "vcpu_dispatcher.cc"):
            sources.append(f"{area}/{name}")
sources += [f"lib/syscalls/{name}.cc" for name in (
    "clock", "debug", "exceptions", "fifo", "futex", "handle_ops", "iob", "object",
    "object_wait", "pager", "port", "profile", "resource", "restricted", "sampler",
    "socket", "stream", "system", "task", "timer", "vmar", "vmo", "zircon")]
sources = list(dict.fromkeys(sources))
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
             "-fno-threadsafe-statics", "-fno-c++-static-destructors", "-std=c++20", "-nostdinc++", "-Os", "-DLK_DEBUGLEVEL=1",
             "-mexception-handling", "-D_KERNEL=1", "-DSMP_MAX_CPUS=1", "-DMAX_CPUS=1", "-DWITH_FRAME_POINTERS=1",
             "-DFUTEX_BLOCK_TRACING_ENABLED=0", "-DEXPERIMENTAL_THREAD_SAMPLER_ENABLED=0",
             "-DJTRACE_TARGET_BUFFER_SIZE=0", "-DMMU_GUEST_SIZE_SHIFT=36",
             "-Wno-gnu-string-literal-operator-template", "-Wno-deprecated-declarations",
             "-Wno-missing-template-arg-list-after-template-kw"]
    flags.extend("-I" + str(p) for p in includes)
    flags += ["-isystem", libcxx, "-idirafter", str(kernel / "lib/ktl/include-after"),
              "-idirafter", str(kernel / "lib/libc/include-after")]

    def compile_one(name):
        obj = build / (name.replace("../", "up-").replace("/", "-") + ".o")
        opts = flags
        if name.endswith(".c"):
            opts = [f for f in flags if f not in ("-std=c++20", "-nostdinc++", "-fno-rtti")]
            opts += ["-x", "c", "-std=gnu17"]
        if name.startswith("vm/") or "lz4" in name:
            opts = [*opts, "-DLZ4_STATIC_LINKING_ONLY", "-DLZ4_STATIC_LINKING_ONLY_DISABLE_MEMORY_ALLOCATION"]
        if "boringssl" in name or name.startswith("lib/crypto/"):
            opts = [*opts, "-DBORINGSSL_NO_CXX", "-DOPENSSL_NO_ASM",
                    "-DOPENSSL_NO_THREADS_CORRUPT_MEMORY_AND_LEAK_SECRETS_IF_THREADED",
                    "-I" + str(kernel / "lib/crypto/boringssl")]
        subprocess.run([cxx or "clang++", *opts, "-c", kernel / name, "-o", obj], check=True)
        return obj

    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        objects = list(pool.map(compile_one, sources))
    counters = build / "counter-layout.S"
    counters.write_text(counter_assembly(bindir / "llvm-nm", objects))
    layout = build / "counter-layout.o"
    subprocess.run([cxx or "clang++", "--target=wasm64-unknown-unknown", "-c", counters, "-o", layout],
                   check=True)
    objects.append(layout)
    archive = build / "libzircon-core.a"
    subprocess.run([bindir / "llvm-ar", "rcs", archive, *objects], check=True)
    archive.replace(out / archive.name)
