# NetBSD on unkernel

A NetBSD kernel compiled to wasm that runs on unkernel's stack: kwemu for
user space, the `js/` host, the same build pipeline. The source is a
NetBSD tree (`vendor/src/netbsd`, sparse, branch `kw-wasm`) with
`kernel/patches/netbsd/` applied: machine-independent patches and the
new `sys/arch/wasm`. `kernel/netbsd.sh` clones, builds the host tools,
kwemu, the kernel and a root file system, and boots it. The model is
NetBSD's `sys/arch/usermode` (the kernel as a hosted process) with its
three host mechanisms replaced.

State (2026-11-28): `kernel/netbsd.sh boot` boots the GENERIC kernel
(the lowered 32-bit module) on the SDK host multi-user from a 1280 MiB
FFSv2 disk of NetBSD 11.1's evbarm64 base and etc sets: `/etc/rc` runs
(syslogd, securelevel 1), getty prints `login:` on the console, root
logs in without a password (and sees neofetch, from root's `.profile`),
and `shutdown -p now` powers off (exit 0); writes persist across boots.
The `image` step sets up pkgin and installs `IMAGE_PKGS` (default
`neofetch`, which brings bash) in one boot of the fresh image: `pkg_add
pkgin` from 11.1's binary packages over FTP (`/etc/pkg_install.conf`:
`PKG_PATH`, which libfetch can list, unlike HTTP, and `CHECK_OSABI=no`
for the 11.99 kernel), then `pkgin -y install` from the same packages over
HTTP (`/usr/pkg/etc/pkgin/repositories.conf`), so `pkgin install NAME`
works in the guest too. About 26 s from rc's start to the login
prompt (Node 24, M-series Mac). dhcpcd configures `kwnet0` from the
host's stack (10.0.2.15/24, gateway 10.0.2.2, DNS 10.0.2.3): `ping`,
DNS and HTTP (`ftp -o - http://example.com/`) work through the CLI's
default backend. `kernel/netbsd.sh run` boots single-user from the
rescue set instead. Both work in Node and Bun. Checked by hand:
`uname`, `df`, `mount`, `ps`, `sysctl`, `awk`, `dmesg`, pipes, tmpfs,
`sleep`, `date`, signal handlers, job control, a fatal SIGSEGV. With
`CPUS=N` the MP kernel runs user processes on N CPUs (2, 4 and 8
tried; SMP). Not there: a bundle, the page.

## Goal and non-goals

- Boot an unmodified NetBSD user space (aarch64 ELF, `evbarm64`
  binaries) on a NetBSD kernel that is itself a wasm module, in Node,
  Bun and browsers, through the existing SDK and page.
- Reuse kwemu, the host imports and the build pipeline as they are. The
  kernel speaks `wasi_snapshot_preview1` and the `unkernel.*` imports
  exactly as Linux does, so `createKernel()` and `cli.ts --kernel` load
  either. The one host change: `js/core/kernel.ts` takes the end of the
  image from `__heap_base` when the module has no `_end`.
- Not a goal: running NetBSD's own aarch64 kernel under emulation (kwemu
  has no EL1), SMP or snapshots in the first version, any change to
  `kw_emu.h`.

## Building and running

```sh
kernel/netbsd.sh all            # clone (sparse, pinned), patch, host tools, kwemu + kernel, root.fs, netbsd.img
kernel/netbsd.sh kernel         # after a source change: zig build, config, make, lower (netbsd32.wasm)
kernel/netbsd.sh rootfs         # vendor/build/netbsd/root.fs from the rescue set (SHA512-pinned), uname from base
kernel/netbsd.sh image          # vendor/build/netbsd/netbsd.img from the base and etc sets (SHA512-pinned)
kernel/netbsd.sh boot           # multi-user from netbsd.img, interactive (Ctrl-] quits); --snapshot keeps it unchanged
kernel/netbsd.sh boot --snapshot --timeout 200 --input $'root\nuname -a\nshutdown -p now\n' --input-delay 50
kernel/netbsd.sh run --timeout 60 --input $'\nls /\nhalt\n' --input-delay 8
kernel/netbsd.sh export         # kernel/patches/netbsd/ from the kw-wasm branch
```

- `CPUS=N` runs `boot` and `run` on the `GENERIC_MP` kernel with
  `--cpus N` (SMP, below).
- `boot` attaches `netbsd.img` with `--disk` (written in place) and
  `root=ld0a`. The image (`do_image`, `kernel/tools/netbsd-image-spec.py`)
  is the sets extracted without root, then `makefs -F spec -N etc`: owner,
  group and mode come from the sets' own mtree lists (`etc/mtree/set.*`),
  and `/dev` is generated for this kernel's majors (NetBSD's `MAKEDEV` is
  evbarm's, whose majors differ; `conf/majors.std`, `majors.storage`).
  `rc.conf` turns off postfix, inetd, cron, makemandb, swap and savecore,
  and turns on dhcpcd (it needs `/dev/bpf`, major 11, and the kernel's
  `bpfilter`); `fstab` has no fsck pass. `boot` keeps the network (the
  CLI's default backend; `--no-net` or `--net-wisp URL` change it). Note the console line in `/etc/ttys` is
  `constty` (240,1), not `console`.
- `run` boots single-user (`--append -s`) with `--initrd root.fs`.
  init has no `/etc/pwd.db` and asks "Enter pathname of shell or RETURN
  for /rescue/sh": answer with an empty line (scripted input starts with
  `\n`). It sleeps 2 s before opening the console (`setctty`).
- The toolchain is Homebrew's clang 22 and lld 22 (`LLVM_BIN`, `WASM_LD`),
  Binaryen 133 (`WASM_OPT`, the lowering: `-g --memory64-lowering
  --table64-lowering -O2` with the MVP extensions the kernel uses),
  and Zig 0.16 for kwemu (`zig build -Dkwemu-jit=true`, the library is
  `zig-out/lib/libkwemu.a`; `KWEMU=none` builds the stubs). No patched
  wasm-ld: stock `wasm-ld` resolves `__start_link_set_*`, so NetBSD's link
  sets work without a linker script. Node needs `--experimental-wasm-jspi`
  (the script passes it). The build is wasm64 (`-mwasm64`); `run` and
  `boot` load the lowered `netbsd32.wasm`.
- NetBSD's host tools come from `build.sh ... -V TOOLS_BUILDRUMP=yes
  tools` (no cross compiler) plus `tools/pax` and `tools/makefs`;
  `nbmake-wasm` is the evbarm wrapper with `MACHINE=wasm` (`MACHINE_ARCH`
  stays `aarch64`: user space is).
- `config` copies `conf/Makefile.wasm` into the build directory: after
  editing it, rerun `nbconfig` (`kernel/netbsd.sh kernel` does). Objects
  are not rebuilt when a header changes (no `make depend`), including
  config's own count headers: after adding a device or changing a
  header, delete the `.o`
  files in `compile/GENERIC` (and `lib/kern`). Adding kwnet left `in.o`
  compiled with `NARP 0` (no ARP table), which traps in `arplookup`.
- `node test/wasi-node.ts --run` (node:wasi) crashes V8 on this kernel
  ("IsOnCentralStack", a GC inside uvwasi's `fd_write` on a JSPI stack);
  use the SDK host.
- Changing NetBSD: commit on `kw-wasm` in `vendor/src/netbsd`, then
  `kernel/netbsd.sh export` so that `kernel/patches/netbsd/` equals
  `format-patch 02172b2d..kw-wasm`. The new files are BSD-2-Clause
  (derived from usermode); the MI patches keep NetBSD's licence.

## What is reused unchanged

- **kwemu** (`src/a64`, `src/emu`) through `include/kw_emu.h` (ABI 5,
  copied into `sys/arch/wasm/include/` by `kernel/netbsd.sh kernel`).
  The kernel owns `struct kw_cpu` (`kw_cpu_storage`, `KW_CPU_SIZE`, in
  `kwemu.c`) and a `struct kw_regs` per LWP (`l_md.md_regs`), writes Sv48
  page tables, calls `kw_run()` and handles the event it returns.
- **The host** (`js/core/kernel.ts`, `wasi.ts`, `jit.ts`): imports,
  exports and `wasm_host_irqs`; `.agents/kernel.md` (Host interface, IRQs
  and time) and `kernel/devices.md` are the specification.

## What changed: three mechanisms

usermode runs user code natively on the host CPU in the kernel's own
address space, protected by `mmap`/`mprotect`; traps arrive as signals;
LWPs switch with `ucontext`. The wasm port keeps usermode's structure and
replaces the mechanisms:

| Mechanism | usermode | `sys/arch/wasm` |
| --- | --- | --- |
| LWP switch | `makecontext`/`swapcontext` (`dev/cpu.c`) | JSPI: suspending import `wasm_switch_to`, promising export `ret_from_fork` (`locore.S`, `process.c`) |
| Trap delivery | `SIGSEGV`/`SIGILL`/`SIGALRM`/`SIGIO` handlers | the `kw_run()` return code (`trap.c`) |
| User memory | software pmap over host `mmap` | Sv48 page tables that kwemu walks (`pmap.c`) |
| Kernel memory | the host's address space | the direct map, `__HAVE_FLAT_KMEM` (below) |
| User ISA | the host's | AArch64 EL0 under kwemu |
| `copyin` | `memcpy` (shared address space) | page-table walk with fault-in (`copy.c`) |
| Host calls | `thunk_*` (~80 libc wrappers) | WASI preview 1 + `unkernel.*` imports (`wasi.c`) |

## Source layout

```
sys/arch/wasm/
  conf/      Makefile.wasm files.wasm std.wasm GENERIC majors.wasm
  include/   the MD headers (usermode's, adapted to 64-bit): param.h types.h
             vmparam.h pmap.h (Sv48 PTE bits) pcb.h proc.h (kw_regs) cpu.h intr.h
             machdep.h kwbus.h ...; reg.h/mcontext.h/elf_machdep.h wrap
             <aarch64/...> with __aarch64__ defined; kw_emu.h; std/ has limits.h,
             stdint.h, stdbool.h, float.h for compiler_rt and kw_emu.h
  wasm/      locore.S machdep.c wasi.c intr.c process.c trap.c syscall.c copy.c
             pmap.c process_machdep.c sys_machdep.c vm_machdep.c kwemu.c stubs.c
             genassym.cf
  dev/       kwbus.c cpu.c clock.c kwcons.c
  compile/   build directories (GENERIC is ignored)
common/lib/libc/arch/wasm/   atomic/atomic_wasm.c (atomic(3) on __atomic builtins);
                             string/Makefile.inc (opt out of libkern.h's builtin macros)
sys/lib/libkern/arch/wasm/   empty Makefile.inc: generic C libkern
```

## Boot and the host interface

`machdep.c`'s `_start` (exported; the host wraps it with
`WebAssembly.promising`) reads the boot arguments with `args_get`
(`-s`, `-d`, ... as boot(8) passes them), sets the memory layout from
`__heap_base` and `memory.size` (64 KiB wasm pages), runs `consinit()`,
`uvm_md_init()`, `pmap_bootstrap()`, takes lwp0's u-area, the message
buffer and the root image from boot memory (all before `uvm_init()`:
`pmap_steal_memory` after it corrupts the free lists), then `kernmain()`
(`init_main.c`'s `main`, renamed with `-Dmain=kernmain`). lwp0's C stack
is the linker's (`--stack-first`, 64 KiB, below the data).

`wasi.c` wraps the preview 1 imports: pointers and sizes are `u32`, so
anything passed lives below 4 GiB (the image does; other buffers bounce).

| Host import | Used for |
| --- | --- |
| `clock_time_get` | timecounter (monotonic), TODR (realtime at boot) |
| `random_get` | declared; entropy is not wired yet ("system needs entropy") |
| `fd_write` 1 / 2 | console / panic text |
| `fd_read` 0, `poll_oneoff` | console input (after IRQ 1, or a poll), `cpu_idle()` |
| `sched_yield` | the yield every 20 ms while user code is busy |
| `proc_exit` | 0 power off, 1 halt, 2 reboot (`cpu_reboot`); a panic traps instead, so the host prints the wasm stack |
| `args_*` | boot arguments |
| `fd_prestat_get`, `path_open`, `fd_filestat_get`, `fd_read`, `fd_close` | the root image: the file `initrd` in a preopened directory (`--initrd FILE`) |
| `unkernel.wasm_switch_to` | LWP switch (suspending) |
| `unkernel.kw_host_jit_caps/compile/free` | kwemu's JIT (linked from libkwemu) |

**Exports** the host reads: `_start`, `ret_from_fork`, the address
globals `wasm_host_irqs` and `__heap_base`, `__indirect_function_table`
(for kwemu's JIT). The host detects SMP by the `wasm_cpu_start` import,
which a UP module must not have.

**Idle**: `cpu_idle()` is a suspending `poll_oneoff` on stdin and the
next timer deadline (a second at most; a zero timeout never suspends, so
the host's event loop would never run), then `wasm_poll_irqs()`, which
runs the clock and the IRQ handlers. Without the poll after the wait,
nothing advances `hardclock` while every LWP sleeps, and `nanosleep`
never returns.

## Memory

- **Kernel**: direct map only, virtual = physical = linear address,
  `phys_base` 0, RAM below 4 GiB (`--mem`). A kernel access to any other
  address is a wasm trap ("memory access out of bounds") or garbage.
- **`__HAVE_FLAT_KMEM`** (MI patches to `uvm_km.c`, `uvm_bio.c`,
  `uvm_pager.c`, `uvm_io.c`, `kern_lwp.c`; the counterpart of Linux's
  `vmalloc-flat`): `uvm_km_alloc` (wired and pageable) and
  `uvm_km_kmem_alloc` (pools, kmem) return physically contiguous pages
  (`uvm_pglistalloc`) at their direct address. `kernel_map` is a
  bookkeeping window above RAM (`VM_MIN_KERNEL_ADDRESS` = memory end,
  8 GiB, `vmparam.h`); `pmap_kenter_pa` and kernel `pmap_enter` record
  its mappings in a two-level table (`pmap.c`) so `pmap_extract` works,
  but the CPU must never dereference a window address. Each MI user of
  the window either goes direct or bounces:
  - `uvm_pagermapin` (genfs, swap): one page is direct (`PMAP_DIRECT`);
    more get a contiguous bounce buffer, always filled from the pages
    (genfs maps already-valid pages it does not read into) and copied
    back by `uvm_pagermapout` for a read; `uvm_pageratop` maps a bounce
    address to its page (async write completion recovers pages that way).
  - UBC (`ubc_uiomove`, `ubc_zerorange`): always direct.
  - `uvm_io` (ptrace, `ps` reading another process's arguments): fault
    each page of the extracted range in, copy through the direct map.
  - lwpctl pages: `lcp_kbase` is the wired page's direct address.
  - Interrupt context (pools grow from the network softints): a single
    page comes from `uvm_pagealloc` (with the reserve when the caller
    cannot wait); a contiguous run fails there instead of calling
    `uvm_pglistalloc`, which asserts it is not in interrupt context.
  - `sosend_loan`: off (`SOSEND_NO_LOAN`).
  A trap with "memory access out of bounds" in a stack with
  `uvm_map`/`uvm_km_alloc(..., UVM_KMF_VAONLY)` or a `kernel_map` address
  in it means another such user.
- **User pmap** (`pmap.c`): Sv48 tables (four levels of 512 8-byte
  entries, 4 KiB pages; `PTE_V/R/W/X/U/G/A/D` at bits 0-7, `PTE_WIRED`
  bit 8, PPN at 10), intermediate tables allocated on demand and freed
  with the pmap. Every change to the current pmap calls
  `kw_flush_tlb_range`; `pmap_activate` (MI calls it around switches and
  in `lwp_startup`) sets `ci_pmap_cur` and `kw_set_pgd`. kwemu never sets
  A or D but faults: `pmap_fault()` sets them and kwemu retries.
  `pmap_enter` sets A (and D for a write) for the access that caused the
  fault. Managed pages keep pv entries (`vm_page_md`) for
  `pmap_page_protect` and the referenced/modified bits. Not used: the MI
  `uvm/pmap` (the direct implementation was smaller than its MD glue).
- **copyin/copyout** (`copy.c`): a page at a time through
  `pmap_user_lookup` (which sets A/D as the access would); on a miss
  `uvm_fault` and retry (at most 10000 rounds). proc0 and kernel threads
  (the kernel pmap) copy directly. `_ufetch_*`/`_ustore_*` are copies;
  `_ucas_*` come from `kern/subr_copy.c`.

## LWPs and context switch

`process.c` + `locore.S`: `cpu_switchto(old, new)` sets `ci_curlwp`,
calls `wasm_arch_switch(prev, next, next_is_new, prev_dead)`, which saves
`__stack_pointer` in a wasm local around the suspending `wasm_switch_to`
(the C stack pointer is one global shared by every stack). A new LWP
(`pcb_new`, set by `cpu_lwp_fork`) is started by the host through the
promising export `ret_from_fork(prev, next)`, which points
`__stack_pointer` at the top of the LWP's u-area (`wasm_lwp_sp`) and
calls `wasm_lwp_start` → `lwp_startup` → `pcb_func(pcb_arg)`; a kernel
thread never returns from it, a user LWP (fork's `child_return`,
`start_init`, `startlwp`) does and enters `wasm_user_loop()`, which never
returns. `oldlwp == NULL` (an exiting LWP) sets `prev_dead`. `curlwp` is
`cpu_info_store.ci_curlwp`; one `struct cpu_info`. No kernel preemption;
`spl` is a variable (`intr.c`).

## User mode, syscalls and signals

`trap.c`'s `wasm_user_loop()` runs the LWP's guest code (`kw_run`, after
`kw_clear_reservation` as ERET clears the monitor) and handles the event,
then `userret()` (`mi_userret`: preemption, signals):

- `KW_EV_SYSCALL` → `syscall()` (`syscall.c`, NetBSD/aarch64's
  convention): the number is the **SVC immediate**, which kwemu does not
  report, so it is read from the instruction at `pc - 4` through the
  pmap; `SYS_syscall`/`SYS___syscall` take it from `x17`; arguments
  `x0`-`x7` then the stack; results in `x0`/`x1`; the carry
  (`kw_regs.nzcv` bit 29) flags an error; `ERESTART` sets `pc -= 4`.
- `KW_EV_FAULT` → `pmap_fault` (A/D), else `uvm_fault` + `uvm_grow`, else
  SIGSEGV (`SEGV_MAPERR`/`ACCERR`), SIGBUS, or SIGKILL on ENOMEM.
- `KW_EV_ILLEGAL` SIGILL, `KW_EV_BREAKPOINT` SIGTRAP, `KW_EV_MISALIGNED`
  SIGBUS.
- `KW_EV_BUDGET`/`KW_EV_INTERRUPT` → slice end: `wasm_poll_irqs()` (the
  clock, the IRQs) and a `sched_yield` to the host every 20 ms. A slice
  is 200k instructions; each syscall and fault costs 1000 of it (as the
  Linux port's `traps.c`, for the same reason).
- Signal frames (`sendsig_siginfo`) are NetBSD/aarch64's: ucontext and
  siginfo on the (alternate) stack, `x0`-`x2` = signo, siginfo,
  ucontext, `x28` = ucontext, `lr` = the trampoline libc registered.
  `cpu_getmcontext`/`setmcontext` map `kw_regs` to `__gregs` (`_REG_SPSR`
  = NZCV) and `__fregs`. `setregs` puts `ps_strings` in `x2`.
- ptrace: `process_machdep.c` reads and writes `kw_regs`; `PT_STEP`
  returns `EINVAL` (kwemu has no single step).

## Interrupts and time

`intr.c`: IRQs are bits in the exported word `wasm_host_irqs` (also
kwemu's `irq_pending`), polled by `wasm_poll_irqs()` from idle and slice
ends, handlers registered with `wasm_irq_establish(irq, fn, arg)`:
console 1 (`kwcons`), net 2, block 3, sync 4. `dev/clock.c`: a one-shot
deadline against `clock_time_get(monotonic)`; `wasm_clock_poll()` runs
`hardclock()` once per elapsed tick (at most a second's worth), the
timecounter is the same clock in nanoseconds, the TODR the realtime
clock (`date` shows the host's time).

## Devices

`dev/kwbus.c` (`mainbus`) attaches `cpu0`, `kwcons0` and `clock0` by
type (`machine/kwbus.h`). `kwcons` is a tty on WASI stdio: output through
`fd_write`, input through IRQ 1 → softint → `fd_read` until empty, and
`cngetc` (the root-device prompt) through `wasi_idle`. `/dev/console` is
`cons` (major 240, `conf/majors.std`).

`dev/ld_kwblk.c` (`ld at kwbus with ld_kwblk`): one `ld` per host disk,
probed with `wasm_driver_block_info` until it fails (`ld0` is the first
`--disk`). The request layout and ops are Linux's kwblk (devices.md): the
segments are the buffer's pages by linear address (`pmap_extract`,
coalesced; a `kernel_map` window address would fail here with EFAULT),
32 slots, `submit` completes at once (<= 0) or later (1, then IRQ 3 and
`reap`). Completions of both kinds go through a `SOFTINT_BIO` softint, so
`lddone` never runs inside ld's start routine. `DIOCCACHESYNC` sends a
flush when the disk has a volatile cache. A read-only disk fails writes
with EROFS.

The root: `md0` when the host gave an `initrd` image (`MEMORY_DISK_DYNAMIC`;
`_start` clears `md_is_root` without one), the device named by `root=`
on the command line (`rootspec`), or else `ld0a` (`cpu_rootconf` sets
`booted_device`). Entropy: a random source (`wasi`, `RND_TYPE_RNG`) whose
callback reads the host's `random_get`.

`dev/if_kwnet.c` (`kwnet0 at kwbus`, when `wasm_driver_net_init` gives a
MAC): an Ethernet `ifnet` on the kwnet protocol (devices.md). TX
linearises each mbuf chain into one buffer (`m_copydata`) for
`wasm_driver_net_send`; RX is IRQ 2 → a `SOFTINT_NET` softint that reads
`rx_len`/`recv` into a buffer and queues `m_devget` copies with
`if_percpuq_enqueue`. No offload is claimed, so NetBSD computes its
checksums; the host computes those of the frames it sends. The
multicast filter is the host's business (ENETRESET is ignored). The console
reads its window size from `wasm_driver_console_size` on open and console IRQs.

## The MI patches and why (kernel/patches/netbsd/)

0001 makes the MI kernel buildable for wasm, 0003-0004 make flat kernel
memory work with user processes; all under `#ifdef __wasm__` or
`__HAVE_FLAT_KMEM`:

- **`sys/cdefs_elf.h`**: wasm's assembler has no symbol aliases (`alias
  = sym`), no `.weak` of an undefined symbol, no `.pushsection`, no
  `.hidden`. `__strong_alias` uses `__attribute__((alias))` on
  `__typeof__(alias)` (the alias must already be declared with its own
  prototype); `__weak_alias` defines nothing, and `arch/wasm/wasm/stubs.c`
  defines each stub this configuration needs as a real function (the
  link says which); ident strings and `__link_set_decl`'s `.hidden` are
  dropped.
- **Typed calls**: a wasm call checks the callee's signature, so NetBSD's
  habit of casting `nullop`/`enodev`/`voidop` to another prototype traps
  at the call ("null function or function signature mismatch").
  `sys/conf.h`'s `nullopen`, `noopen`, ... are functions (`stubs.c`);
  `subr_pool.c`'s `NO_CTOR`/`NO_DTOR` and `pool_cache_transfer`'s
  xcall, `subr_ipi.c`'s nullop IPI are typed. Remaining `__FPTRCAST`
  sites (`kern_hook.c`, `subr_vmem.c`, `if_ethersubr.c`, `kern_veriexec.c`,
  `sys/sdt.h`) cast back before calling or are not reached; a trap with
  that message means another one.
- **`kern_stub.c`**: the SA compat aliases are skipped; **`kern_lock.c`**:
  `kernel_lock` is an alias with a complete type; **`libkern.h`**:
  `__LIBKERN_STRING_IMPL` lets the C `strlen.c` etc. not see the builtin
  macros (clang refuses to define `__builtin_strlen`).
- **`uvm_km.c`, `uvm_bio.c`, `uvm_pager.c`, `uvm_io.c`, `kern_lwp.c`,
  `sys/lwpctl.h`**: `__HAVE_FLAT_KMEM` (Memory).
- Build-system facts: `-D__NetBSD__ -D__ELF__` are needed (the triple is
  `wasm64-unknown-unknown`); config's unused-option check is an absolute
  `.equiv` symbol, which `Makefile.wasm`'s `.BEGIN` strips from the
  generated headers; `vers.c`'s ELF note is off (`NVFLAGS=-n`);
  `LIBKERN_ARCH=wasm` and `COMMON_MACHINE_ARCH=wasm` select the generic C
  libkern and `common/lib/libc`; `__builtin_return_address` is 0
  (`machine/cdefs.h`); `SYSTEM_LD_TAIL_DEBUG` is off (llvm-objcopy cannot
  split a wasm module), so `netbsd` carries its DWARF (25 MB).

## Milestones

1. **Link and banner** (done 2026-11-28).
2. **MI boot** (done 2026-11-28): autoconf, kernel threads, the clock,
   process 1, the root device prompt with a working console.
3. **User mode** (done 2026-11-28): kwemu linked, the Sv48 user pmap,
   copyin/copyout, the `kw_run` loop, syscalls and signals, the root
   image from the host's initrd; the rescue set's `init -s` and `sh` run.
4. **Disks and multi-user** (done 2026-11-28): `ld_kwblk`, root on `ld0a`
   from the base and etc sets, `/etc/rc` to `login:`, entropy from
   `random_get`, the lowered 32-bit module.
5. **Network** (done 2026-11-28): `if_kwnet`, dhcpcd, ICMP, DNS and TCP
   through the SDK's stack.
6. **SMP** (user processes on every CPU, 2026-11-28; below), a **bundle** (the
   kernel and a disk image the page can fetch), the page, **snapshots**
   (parking).

## SMP

`GENERIC_MP` (`options MULTIPROCESSOR`, `makeoptions KW_SMP="1"`) is the
same tree linked with `--shared-memory --max-memory=4294967296` and wasm
atomics (`-matomics -mbulk-memory`), with kwemu built with
`-Dkwemu-atomics=true` (`vendor/build/kwemu-smp`); `GENERIC` stays
uniprocessor and never imports `wasm_cpu_start` (the host's sign of an
SMP kernel). `CPUS=N kernel/netbsd.sh boot|run` loads the MP kernel with
`--cpus N`. State (2026-11-28): 2, 4 and 8 CPUs boot multi-user (rc,
login, network, `shutdown -p` from any CPU), and **user processes run on
every CPU**.

Measured (2026-11-28, Node 24, an M-series Mac with 4 performance and 6
efficiency cores; `/usr/bin/time -p` of parallel `awk` loops):

| Jobs | JIT | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs |
| --- | --- | --- | --- | --- | --- |
| 4 x 3M iterations | on | 7.53 s | 4.12 s | 3.56 s | |
| 8 x 3M iterations | on | | | 7.74 s | 7.56 s |
| 8 x 1M iterations | off (`--no-jit`) | 18.13 s | | 9.21 s | 4.97 s |

Placement is even (2 jobs per CPU on 4 CPUs, 1 on 8). **Why the JIT
scales less** (2026-11-28; within one boot, single job and an 8-job
batch three times each):

| 8 x 3M iterations | 1 CPU | 4 CPUs | 8 CPUs |
| --- | --- | --- | --- |
| default (Liftoff, then TurboFan) | 13.7-16.4 s | 7.6-9.7 s | 5.5-6.0 s |
| `node --no-liftoff` | 14.3-15.2 s | | 3.8-4.2 s |

1. **V8 tier-up starved by busy cores** (the main part). V8 runs a new
   wasm function in Liftoff (here about 5x slower than TurboFan) and
   tiers it up on background threads, which have no idle cores when every
   guest CPU is busy; each CPU's kwemu compiles its own modules, so each
   waits for its own tier-up. Per-thread profiles (`node --cpu-prof`,
   one per CPU thread) show the busy time in compiled modules
   (`wasm-function[0]`), `kw_run` and `jitcore.enter`, nothing in the
   kernel (no spinning, no shootdown waits). `--no-liftoff` (TurboFan
   at the first call) takes 8 CPUs from 2.5x to 3.7x and changes 1 CPU
   not at all; process-wide it costs compile time where little code is
   hot (a64/performance.md, Rejected designs: Claude Code `--help` 4.7
   against 3.3 s), so it is a measurement here, not a setting.
2. **The host**: 8 copies of a TurboFan wasm loop in Node workers run
   1.36x slower each than one alone (0.53 against 0.39 s; 4
   performance + 6 efficiency cores), a ceiling of about 5.9x at 8.
3. **The MP build**: one job alone takes about 2.0 s on `GENERIC_MP`
   against 1.7 s on `GENERIC`, pinned to one CPU or not (so not cold
   per-CPU JIT caches); shared memory and atomics (the Linux SMP build
   measured -7% on a memory loop).
Each CPU's pending word has a 128-byte line of its own
(`wasm_cpu_irq_words`, `wasm_host_irqs[32]`): compiled code polls it
with an atomic load at every block end, and the secondaries' words used
to share a line with the next CPU's `cpu_data`, which other CPUs write.
Within the noise above it was not separable; the Linux port's notes ask
for it (kwemu.md, JIT on several CPUs).

- **Model** (the Linux port's, kernel/smp.md): every CPU is another
  instance of the module on the shared memory, in a thread of its own
  (the host's `wasm_cpu_start`). Wasm globals are per instance, so
  `__stack_pointer` and `curcpu()` (`wasm_curcpu_g`, locore.S; CPU 0 sets
  it first thing in `_start`) are per CPU. `cpu_info_store[MAXCPUS]`
  (32) is indexed by `cpu_index`; `CPU_INFO_FOREACH` walks it up to
  `ncpu` (at least 1: `main` asserts the boot CPU is seen before
  `mi_cpu_attach`). The boot CPU is `ci_hatched` from the start: IPIs and
  shootdowns skip CPUs that are not (missing it, every cross call from a
  secondary waited forever for CPU 0: `mount_ffs` asleep on `xchigh`).
- **Count**: the host's `wasm_cpu_count()` (`--cpus N`), capped by
  `MAXCPUS` and the `ncpu=` boot argument; kwbus attaches that many
  `cpu`s.
- **Shared data**: the first instance's start function initialises the
  data segments while `__wasm_init_memory_flag` reads 0; it is exported,
  the host checks it reads 2 before starting a secondary, and `_start`
  keeps its page out of the allocator (its address from `wasm_init_flag`).
- **Bring-up**: `cpu_attach` runs `mi_cpu_attach` for each secondary and
  allocates its kwemu state (`KW_CPU_SIZE`, 9 MiB, contiguous). After
  autoconf `cpu_boot_secondary_processors` calls `wasm_cpu_start(cpu,
  idle)` and waits (`kpause`, up to 30 s) for `ci_hatched`. The new
  instance enters `kw_secondary_entry(idle)`, which moves to the idle
  LWP's u-area before any C, then `wasm_secondary_start`: set curcpu,
  `ci_curlwp`, its kwemu (`kw_cpu_init` must run on the CPU: it asks
  that instance's host about the JIT), the clock, `kcpuset_running`,
  then `idle_loop`.
- **LWPs stay on their first CPU.** A JSPI stack belongs to the host
  thread that made it, so `wasm_lwp_start` sets `LP_BOUND` on every LWP
  at its first run (the flag is its own and it is off every run queue
  then, so `spc_mcount` stays right); lwp0 is bound in `_start`, idle and
  per-CPU kthreads are bound by `kthread_create`. The scheduler never
  moves a bound LWP, so placement at creation is all the balancing there
  is: on wasm `sched_takecpu` gives every new LWP, vfork children too,
  the online CPU with the fewest runnable LWPs (`sched_wasm_place`,
  kern_runq.c; the stock code keeps a vfork child on its parent's CPU
  and scatters it after `execve`, too late here). `lwp_migrate` (affinity)
  leaves a bound LWP where it is. `cpu_switchto` asserts a resumed LWP
  is on its CPU. Moving LWPs where their stack can be dropped (as
  Linux's `ARCH_TASKS_STAY_ON_CPU`, with `wasm_stack_drop`) is not done.
- **Interrupts**: each CPU polls its own word (`ci_irq_word`); CPU 0's
  is `wasm_host_irqs`, where all device bits arrive. IPIs are bits 24-29
  (`machine/intr.h`): XCALL (`xc_ipi_handler`, for `xc_send_ipi`),
  GENERIC (`ipi_cpu_handler`, for `cpu_ipi`), RESCHED (the scheduler
  already set `ci_want_resched`), HALT (`cpu_reboot`), KICK (only ends a
  wait or a `kw_run`), DEFER (device work for CPU 0). `wasm_ipi_send` ORs
  the bit in atomically and `memory.atomic.notify`s the word. A
  secondary idles in `memory.atomic.wait32` on its word; CPU 0 idles in
  `poll_oneoff`, and its host also ends that wait when its word changes.
  Each CPU runs its own `hardclock` (callouts are per CPU) from its own
  deadline. **Spin loops take IPIs**: `SPINLOCK_SPIN_HOOK` and
  `SPINLOCK_BACKOFF_HOOK` (`machine/lock.h`) run `wasm_spin_hook`, which
  takes this CPU's IPIs other than device work (not when already in an
  interrupt), as a CPU spinning with interrupts open would.
- **Halt**: a secondary halts in `memory.atomic.wait32` forever; CPU 0
  halts in `poll_oneoff` (and clears its word first), so its host can
  take the exit of the CPU that powers off; blocking its thread left
  `shutdown -p` from a secondary waiting for the host's timeout.
- **Devices run on CPU 0.** A secondary's host serves only
  `clock_time_get`, `random_get`, `fd_write`, `sched_yield`,
  `proc_exit`, the task switch and the JIT (js/core/cpu.ts); anything else
  is fatal there. `wasm_cpu0_request(what)` sets a bit in
  `wasm_defer_pending` and IPIs CPU 0, which runs the handler from its
  poll (interrupt context): `ld_kwblk` queues a request started on
  another CPU in `sc_pending` for CPU 0 to submit (its slot lists have a
  spin mutex); `kwnet` hands a transmit started elsewhere to a
  `SOFTINT_NET` softint on CPU 0 (bpf may not run in interrupt context),
  as it does for `kwnet_init`'s look for frames.
- **TLB shootdown** (`pmap_flush_user`): after a change to a pmap, every
  other hatched CPU whose `ci_pmap_cur` is that pmap gets `ci_tlb_req`
  incremented; if its `ci_user_pmap` is the pmap (it is inside `kw_run`
  with it), it gets KICK (kwemu polls its word at block ends) and the
  changer spins until it has left. A CPU sets `ci_user_pmap` before
  checking `ci_tlb_req` and flushes everything if it moved (trap.c), so
  one side always sees the other (seq_cst stores and loads on both).
  copyin's software walk reads the tables themselves, but a page another
  CPU unmaps and frees while a copy is in flight is not protected
  against (open).
- **pmap locking**: one adaptive mutex (`pmap_mtx`) over user page
  tables and pv lists; nothing allocated under it sleeps (NOWAIT pool and
  pages), and `pmap_enter` without `PMAP_CANFAIL` drops it to
  `uvm_wait` and retries; the window table has a spin mutex and its pages
  are allocated outside it.

Next:
1. Tier-up: per-module TurboFan works (V8 `compilationHints`, kwemu.md,
   Optimizing tier per module; hints on every module match
   `--no-liftoff`), but it pays only for modules that stay hot; kwemu's
   `hot` bit misses awk's loop. A long-running-region signal in kwemu is
   next.
2. Moving LWPs where their stack can be dropped, so long-lived processes
   are balanced too (today only placement at creation balances).
3. A stress test (`make -j`, network traffic under load) and the copyin
   race above.

## Risks and open questions

- **Typed calls** are the systemic wasm incompatibility: any remaining
  cast of a function pointer to a different prototype traps when called.
- **Window users**: any MI code that maps pages into `kernel_map` and
  dereferences the address breaks the same way `pager_map`, UBC, uvm_io
  and lwpctl did (Memory). Known not yet handled: `vmapbuf` (physio into
  user buffers) panics, and `ld_kwblk` refuses such a buffer (EFAULT); `kmem` above `MAXPHYS`-sized requests is
  physically contiguous and may fail when memory is fragmented.
- **UBC always direct**: a `read(2)` into a mapping of the same file
  (`UBC_ISMAPPED`) may fault on a page UBC holds busy; untested.
- **The SVC immediate** costs a page-table walk per syscall; a kwemu
  event field for it would avoid that (an ABI change).
- **License**: kwemu is GPL-2.0-or-later and is linked into the kernel;
  the module is GPL-covered as a whole. Decide before publishing images.

## FreeBSD

The FreeBSD port (freebsd.md) uses the same mechanisms on a `sys/wasm`
machine written from scratch. Its flat kernel memory is an option of
FreeBSD's MI VM (`VM_FLAT_KMEM`), and its typed indirect calls are fixed
in the MI code.
