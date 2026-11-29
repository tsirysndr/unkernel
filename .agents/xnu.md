# XNU on wasm

XNU xnu-11417.140.69 (macOS 15.6's kernel, Darwin 24.6.0) built as one
wasm64 module (machine config `ARM64^WASM`, `osfmk/wasm` and
`bsd/dev/wasm` in `vendor/src/xnu`, branch `kw-wasm`), on the same host
as the Linux and BSD kernels (the SDK, `js/`). kwemu runs unmodified
macOS arm64e programs: dyld, the shared cache, launchd, zsh. The root is
an HFS+ disk built from the Mac it runs on. `kernel/xnu.sh` builds it
(src, kernel, image, all, boot, export); `kernel/patches/xnu/` is the
durable record of the branch. Read netbsd.md first: the host interface
and typed indirect calls work the same way here, and this file says what
XNU needed differently.

It runs on macOS only. MIG needs Xcode's clang, the image needs hdiutil,
and the user space is this Mac's own. Apple's binaries are not
redistributable, so the image is never published.

## What is reused

- The host interface: WASI for the console, clocks, random and exit;
  `wasm_switch_to` (JSPI) for the context switch; `wasm_host_irqs`; and the
  kwblk protocol (`bsd/dev/wasm/kwblk.c`: `/dev/disk0` and `/dev/rdisk0`).
- kwemu through `include/kw_emu.h` (ABI 5), copied to
  `osfmk/wasm/kw_emu.h` by `kernel/xnu.sh kernel`. The kernel links kwemu
  with the JIT (`zig build -Dkwemu-jit=true`).
- The arm64 user ABI and most of `osfmk/arm64`: thread state, signals,
  the syscall convention (x16, carry flag). `osfmk/wasm` replaces the
  pieces that touch hardware: pmap, cswitch, locore, intr, trap, cpu and
  machdep.

## The kexts

A kernelcache's kexts are built into the kernel. `bsd/dev/wasm/kw_kexts.c`
starts them:

- libpthread-536's `kern/` (pthread.kext) and hfs-683.120.3's `core/` and
  `hfs_encodings/`. They are built against the installed Kernel.framework
  headers, as kexts are (`do_kexts` in `kernel/xnu.sh`), into
  `vendor/build/xnu/libkwkexts.a`. `kernel/tools/xnu-kpi-thunks.py` turns
  the KPI aliases in `config/*.exports` into wasm thunks.
  `kernel/tools/xnu-kext/` holds what the kexts' Xcode projects would
  provide: TargetConditionals.h, the AppleKeyStore stub, and HFS's start
  routine.
- Open stand-ins for closed kexts:
  - `osfmk/wasm/kwcrypto.c` is corecrypto's provider: MD5, SHA-1, SHA-2,
    AES ECB and CBC, and the host's RNG.
  - `bsd/dev/wasm/kw_amfi.c` is AMFI. It answers entitlement queries from
    the signature's XML and misses every trust-cache query. Nothing is
    enforced.
  - `iokit/Kernel/KWPlatformExpert.cpp` is the platform driver. It matches
    `unkernel,wasm`, brings the CPU up, publishes IORTC, and its
    haltRestart calls the host's exit.

Closed arm64e kexts (APFS, AppleMobileFileIntegrity) do not load: that
needs a bridge that runs their arm64e code in kwemu in kernel mode and
thunks their calls into the kernel. Until then the root is HFS+.

## What XNU needed

- **Flat kernel memory.** Kernel VA = PA inside an arena.
  - `pmap_virtual_region` reserves everything outside the arena.
  - A kernel mapping of a page outside the arena is a bounce: `pmap_enter`
    copies the page to the arena page at the VA, and `pmap_remove` copies
    it back (`kw_bounce` in `osfmk/wasm/pmap.c`).
  - Pageable kmem is wired (KMA_PAGEABLE is cleared).
  - The kernel never faults on its own accesses. Wrappers around
    `vm_map_enter` and `vm_map_copyout_internal` wire kernel-map mappings
    of objects as they are made (`kw_kernel_prefault`, `osfmk/vm/vm_map.c`).
  - The compressor pool is 1/8 of the arena, and IOKit's pageable maps
    are capped at 16 MB.
- **Sign extension.** XNU packs zone and SMR addresses on the assumption
  of a negative kernel half. On wasm, `zone_meta_to_addr`, the zone queue
  encoding and `smr_hash` use plain integer math.
- **Typed indirect calls.**
  - Continuations, thread calls, iodone callbacks and syscalls are called
    through every type they are used as. `kw_call_continuation`,
    `kw_call_fn1` and `kw_call_fn2` (`osfmk/wasm/cswitch.c`) pick the
    signature with `ref.test`. The helpers `kw_fntype_*` are hand-written
    in `locore.s`, which is assembled with `--no-type-check` because the
    table is table64 and clang's builtin truncates the index.
  - The devsw stubs (`enodev`, `nulldev`), `vn_default_error` and `nullop`
    get typed variants.
  - Strategy routines return void.
- **Division by zero.** arm64 gives 0 where wasm traps. The places that
  divide by zero at boot are guarded: kalloc's sizing and clutch.
- **Boot without hardware.** The device tree (`osfmk/wasm/devicetree.c`)
  has no `/options`, so no NVRAM. `/chosen/asmb` turns SIP off. Boot
  progress is skipped without video. `iokit_post_constructor_init` runs
  after the C++ constructors. `IOFindBSDRoot` asks `kwblk_root()` first.
- **User space.**
  - The CPU subtype is arm64e. kwemu implements keyless pointer
    authentication, LRCPC and TBI (a64/isa.md), and the dyld pager
    signs with no key.
  - A code directory with a platform identifier makes a platform binary,
    as a trust cache would.
  - Exec never asks taskgated about an image (`process_signature`). AMFI
    would have marked the signature CS_SIGNED; without that, every exec
    waits on taskgated, taskgated's own exec included.
  - Static Mach-O executables are allowed.
  - Audit is configured in (launchd needs `setaudit`).

## The root disk

`kernel/tools/xnu-rootfs.sh` makes a 10 GB HFS+ image with hdiutil. It
holds:

- From this Mac: the arm64e dyld shared cache at its cryptex path; /bin,
  /sbin and /usr; SystemVersion.plist; the file system bundles; and the
  time zone database.
- From `kernel/tools/xnu-root/`: launchd's configuration (a trimmed
  `/System/Library/xpc/launchd.plist` made by `xnu-launchd-plist.py`, with
  the jobs in `daemons` and a console getty), /etc (pam_permit for login,
  sudo and su; ttys), stubs for the fsck and BootCacheControl boot tasks
  (launchd's boot waits forever on `BootCacheControl tag` without the
  BootCache kext), and the default user (`XNU_USER`,
  default `mac`, uid 501, in admin and wheel) with passwordless sudo
  through `/etc/sudoers.d`.
- The brew and port tools, with no packages: a shallow clone of
  /opt/homebrew, owned by the user, and MacPorts' base files.

hdiutil gives every file to the user who made the image, and cp cannot
set setuid bits. `kernel/tools/hfs-chown.py` rewrites owners and modes in
the catalog offline: everything goes to root, except what the manifest
(collected from the source files) says.

## Milestones

As of 2026-11-29 on one CPU, an M-series Mac host with 1 GiB of guest
memory:

- launchd runs its boot tasks, then starts syslogd and the console getty
  from the trimmed cache. The prompt comes in under 5 minutes.
- `mac` logs in without a password to zsh. `uname -a` gives Darwin 24.6.0
  arm64 and `sw_vers` macOS 15.6. `brew` and `port` are in
  /opt/homebrew/bin and /opt/local/bin.
- corecrypto's FIPS self-tests pass in user space.

## Running

```sh
kernel/xnu.sh all                  # sources, kernel, image
kernel/xnu.sh boot                 # multi-user to a console login: mac, no password
kernel/xnu.sh boot --append "kw_trace=2 kw_hang=60"
```

Boot args (`osfmk/wasm/trap.c`, `intr.c`):

- `kw_trace=1` logs exceptions. It exhausts Node's heap on long runs.
- `kw_trace=2` also logs syscalls with their paths.
- `kw_hang=SECONDS` dumps every thread with its user backtrace when
  nothing has run for that long.

`vm_shared_region` prints the shared cache's slide under `kw_trace`.

## Known gaps

- sudo is not in macOS's /usr/bin as copied. It is setuid root and not
  readable by an ordinary user, so the image has its configuration but not
  the program.
- One CPU (`ml_set_max_cpus(1)`); no network; no APFS or other closed
  kexts.
