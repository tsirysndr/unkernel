# Toolchain

## clang plus a patched wasm-ld 22

- clang (21 or newer, 22 tested) and the llvm-* tools come from the
  system. Only `lld` is built (`vendor/build/lld22`), from
  `vendor/src/llvm22`: detached `llvmorg-22.1.8` (tag and commit checked
  after the clone) plus `kernel/patches/llvm/`. `vendor/toolchain/bin`
  links the patched linker together with the system tools.
- The patches: Joel Severin's GNU-ld linker-script support and
  weak-signature fix, forward-ported from LLVM 18 (stock wasm-ld has no
  linker scripts, which the kernel link needs), plus two fixes for
  non-shared memory.
- Why LLVM 22 and not linux-wasm's LLVM 18: clang 20 and later and Zig emit
  table64 `call_indirect` for wasm64, and an LLVM 18 wasm-ld links such
  objects into an invalid module.
- To change wasm-ld, commit in `vendor/src/llvm22`, then:

  ```sh
  kernel/build.sh toolchain        # ninja -C vendor/build/lld22 lld, then relink vendor/toolchain/bin
  rm kernel/patches/llvm/*.patch
  git -C vendor/src/llvm22 format-patch -N -o "$PWD/kernel/patches/llvm" llvmorg-22.1.8..HEAD
  ```

  build.sh applies each patch whose subject's first line is not in the
  log after the pinned commit, so keep the subjects; one whose subject is
  there with other content (`git patch-id`) stops it, with the reset to
  run. It stamps the toolchain with the patches' checksum
  (`vendor/toolchain/bin/.llvm-patches`): a kernel build rebuilds a
  toolchain whose patches were added or changed since.
- Kbuild runs everything through `kernel/tools/fake-llvm/llvm-wrapper.py`.

## Binaryen

`kernel/build.sh binaryen` downloads release 134.a (checksum pinned) into
`vendor/toolchain/binaryen`. `lower` uses `$WASM_OPT`, then that copy, then
`PATH`, and needs version 134+ (earlier versions drop `atomic.fence` in
`--precompute` under `-O2`) and `--table64-lowering`. If none is found and the
download fails, `lower` fails and removes a stale `vmlinux32.wasm`.

## Zig 0.16

`kernel/tools/env.sh` picks `$ZIG`, else `vendor/toolchain/zig`, else the
first real Zig 0.16 on `PATH` (other versions, and wrapper scripts, are
skipped); with none, `need_zig` fetches the pinned release (`ZIG_VERSION`
and its checksums in env.sh) into `vendor/toolchain/zig`. A `$ZIG` of
another version is an error.

The API differs from 0.13-0.15. Examples of all of these are in
`src/emu/harness_native.zig` and `build.zig`:

- `pub fn main(init: std.process.Init)` provides `init.io`, `init.gpa` and
  `init.arena`.
- I/O goes through `std.Io`: `std.Io.File.stdout().writeStreamingAll(io, ...)`,
  `std.Io.Dir.cwd().readFileAlloc(io, path, gpa, .limited(n))`,
  `std.Io.Clock`.
- `std.ArrayList(T)` is unmanaged: initialise it with `.empty` and pass the
  allocator to each call.
- build.zig uses `root_module = b.createModule(...)`,
  `b.addLibrary(.{ .linkage })` and `b.addTranslateC`.
- kwemu is built for wasm64 with cpu `mvp` plus bulk memory, sign-ext,
  nontrapping-fptoint and mutable globals, which the kernel's C objects
  (clang's `generic` cpu) need anyway; no atomics (`-Dkwemu-atomics` adds
  them for an SMP kernel).
- The guest programs (kwtest, kwbench, glimmer, kwtty, kw9p, kwvsock,
  kwshm) are built with `zig cc` (`aarch64-linux-musl`, `-mcpu=generic`,
  static); abitest freestanding (`aarch64-linux-none`, `-nostdlib`).
- `zig build test` compares the A64 test guests with `qemu-aarch64`
  (`QEMU_AARCH64=` names another binary) and skips the comparison, with a
  note, when it is missing; `setup.sh --check` reports it as optional.

## Host tools

- `kernel/tools/env.sh` `use_real_host_tools` links the first real ELF
  binary of m4, bc, flex, bison, gcc, clang, cmake, ninja and others into
  `vendor/toolchain/host-bin`, puts that first on `PATH`, and sets `M4`. A
  wrapper script on `PATH` that does not pass stdin through breaks flex
  (its m4 pipe) and `echo $HZ | bc` in the kernel build. On a normal host
  this changes nothing.
  On a host with such a wrapper, running `make` yourself (measuring an
  option, a throwaway `KOUT`) with a changed `.config` regenerates
  `timeconst.h` with `HZ == 0` ("Totally bogus HZ value!"). Put the real
  tools first on `PATH` for such runs.
- Do not hard-code `/usr/bin` paths or home-directory fallbacks.
- `setup.sh` runs only ELF binaries for its version checks, so a wrapper
  that installs packages on first use is never triggered.

## macOS host

A macOS host cannot build the kernel natively: the Linux tree has file names
that differ only in case (APFS is case-insensitive by default), and Kbuild
wants GNU tools and `elf.h`. `kernel/build.sh` therefore runs every step in
a Linux container when `uname -s` is Darwin (`use_docker_host` in
`kernel/tools/env.sh`; `KW_DOCKER=1` forces it on Linux, `KW_DOCKER=0`
builds natively), through `kernel/tools/docker-build.sh`:

- The image is `unkernel-build:<hash of kernel/tools/Dockerfile>` (Ubuntu
  24.04, clang/lld/llvm 22 from apt.llvm.org, Zig 0.16.0 and Node 26 (the
  distro builds boot a guest, which needs JSPI; Node 24 has it only behind a
  flag) with pinned checksums, the packages setup.sh checks for), built when
  missing.
- The checkout is mounted at `/work`. The trees that need a case-sensitive
  file system and the large outputs are Docker volumes mounted over their
  places: `kw-linux` (`vendor/src/linux-wasm-kernel`), `kw-llvm`
  (`vendor/src/llvm22`), `kw-lld` (`vendor/build/lld22`), `kw-toolchain`
  (`vendor/toolchain`), `kw-kout` and `kw-kout-smp` (`vendor/build/kernel`,
  `kernel-smp`), `kw-distro` (`vendor/build/distro`: tar as root cannot
  give the staging trees their owners and modes on the bind mount) and
  `kw-cache` at `/kw` (Zig's caches). The bundle and the base initramfs
  land in the host's `vendor/build` as usual.
- When a step ends, build.sh copies `vmlinux`, `vmlinux32.wasm` and
  `.config` of each kernel it has to the host's `vendor/build/kernel` and
  `kernel-smp`, and the distro images (`NAME.erofs`, `NAME.ext4`,
  `NAME.id`) with `distros.json` to its `vendor/build/distro`
  (`publish_outputs`), so `node js/cli.ts`, `--kernel
  vendor/build/kernel/vmlinux32.wasm` and checking `.config` work on the
  host. The rest of those trees, and the kernel tree itself, are reached
  with `kernel/build.sh shell` (an interactive shell in the container):
  that is where to commit on `kw-arm64-user` and run `kernel/build.sh
  patches` (kernel.md).
- `KW_ZFS`, `KW_SMP`, `JOBS`, `KWEMU_JIT`, `KWEMU_STATS`, `KSRC`, `KOUT`,
  `KOUT_SMP`, `ZSRC`, `LINUX_REPO`, `ZFS_REPO` and the `KBUILD_BUILD_*`
  stamps pass through; paths among them are container paths (a `KSRC`
  worktree under `/kw`, say). `KW_BUILD` does not (the volumes sit at the
  default places). A `KOUT` under `/work/vendor/build` is on the host mount
  and is not copied.
- The scripts themselves stay portable: `kernel/tools/env.sh` has `abspath`
  (no `realpath -m` on macOS), `ncpu` (no `nproc`) and `sha256_of` (no
  `sha256sum -c`); build.sh has `utc_date` (no `date -d`). The guest builds
  (`guest/`) are Linux-only and run in the container too.
- The BSD and XNU kernels (`kernel/netbsd.sh`, `freebsd.sh`, `openbsd.sh`,
  `xnu.sh`) build natively on macOS and do not use the container.

## Pinned downloads

The kernel base commit and the LLVM tag and commit are in build.sh, and
so is the SHA-256 sum for Binaryen 134.a; the guest's (the Alpine 3.24.4 aarch64
minirootfs, Debian, busybox-static, erofs-utils, lz4, zstd) in
`guest/**/pins.sh` (erofs-utils is patched: `guest/tools/erofs-utils-patches/`,
data in tar order and the metadata zone in front, for the distro images'
layout; guest/README.md) (`ALPINE_TARBALL=file` overrides the download);
the Vulkan headers guest Vulkan's ICD builds against in `vk/pins.sh`, and
so are shaderc 2026.4 and its glslang, SPIRV-Tools and SPIRV-Headers
commits, from which `vk/glslc.sh` builds a host glslc (and installs the
SPIR-V headers) into `vendor/toolchain/glslc` for
`test/vk/guest/build-llama.sh` (`GLSLC=` names another). wterm (`@wterm/dom`
0.5.10, Apache-2.0) is an npm dependency of `web/`, pinned exactly and
locked in `pnpm-lock.yaml` (see web.md).
