# NetBSD on unkernel

A NetBSD kernel compiled to wasm that runs on unkernel's stack: kwemu for
user space, the `js/` host, the same build pipeline. The source is a
NetBSD tree (`vendor/src/netbsd`, sparse, branch `kw-wasm`) with
`kernel/patches/netbsd/` applied: a small machine-independent patch and
the new `sys/arch/wasm`. `kernel/netbsd.sh` clones, builds the host tools
and the kernel, and boots it. The model is NetBSD's `sys/arch/usermode`
(the kernel as a hosted process) with its three host mechanisms replaced.

State (2026-11-28): the GENERIC kernel builds and boots on the SDK host
(`kernel/netbsd.sh run`) through autoconf (`mainbus0`, `cpu0`, `kwcons0`,
`clock0`), forks process 1, fails to mount the empty `md0a` and stops at
NetBSD's `root device (default md0a):` prompt, where the console works
(`halt` halts). kwemu is not linked yet and there is no user mode: the
pmap has only the kernel side, `trap.c` and `copy.c` are stubs.

## Goal and non-goals

- Boot an unmodified NetBSD user space (aarch64 ELF, `evbarm64`
  binaries) on a NetBSD kernel that is itself a wasm module, in Node,
  Bun and browsers, through the existing SDK and page without host
  changes.
- Reuse kwemu, the host imports and the build pipeline as they are. The
  kernel speaks `wasi_snapshot_preview1` and the `unkernel.*` imports
  exactly as Linux does, so `createKernel()` and `cli.ts --kernel` load
  either.
- Not a goal: running NetBSD's own aarch64 kernel under emulation (kwemu
  has no EL1), SMP in the first version, snapshots in the first version,
  or any change to `kw_emu.h`.

## Building and running

```sh
kernel/netbsd.sh all            # clone (sparse, pinned), apply the patches, build nbmake/nbconfig, build the kernel
kernel/netbsd.sh kernel         # config + make after a source change (sys/arch/wasm/compile/GENERIC/netbsd)
kernel/netbsd.sh run --timeout 20 --input $'halt\n' --input-delay 3   # boot on js/cli.ts
kernel/netbsd.sh export         # kernel/patches/netbsd/ from the kw-wasm branch
```

- The toolchain is Homebrew's clang 22 and lld 22 (`LLVM_BIN`, `WASM_LD`);
  no patched wasm-ld is needed: stock `wasm-ld` resolves
  `__start_link_set_*`/`__stop_link_set_*`, so NetBSD's link sets work
  without a linker script. Node needs `--experimental-wasm-jspi` (the
  script passes it). The module is wasm64 (`-mwasm64`); the lowered 32-bit
  build and the bundle are not set up yet.
- NetBSD's host tools come from `build.sh ... -V TOOLS_BUILDRUMP=yes
  tools` (no cross compiler), and `nbmake-wasm` is the evbarm wrapper with
  `MACHINE=wasm` (`MACHINE_ARCH` stays `aarch64`: user space is).
- `config` copies `conf/Makefile.wasm` into the build directory: after
  editing it, rerun `nbconfig` (`kernel/netbsd.sh kernel` does). Objects
  are not rebuilt when a header changes (no `make depend`); delete the
  `.o` files in `compile/GENERIC` (and `lib/kern`) after a header change
  that matters.
- `node test/wasi-node.ts --run` (node:wasi) crashes V8 on this kernel
  ("IsOnCentralStack", a GC inside uvwasi's `fd_write` on a JSPI stack);
  use the SDK host.
- Changing NetBSD: commit on `kw-wasm` in `vendor/src/netbsd`, then
  `kernel/netbsd.sh export` so that `kernel/patches/netbsd/` equals
  `format-patch 02172b2d..kw-wasm`. The new files are BSD-2-Clause
  (derived from usermode), the MI patch keeps NetBSD's licence.

## What is reused unchanged

- **kwemu** (`src/a64`, `src/emu`) through `include/kw_emu.h` (ABI 4,
  copied to `sys/arch/wasm/include/kw_emu.h` by hand for now). The
  contract is OS-neutral: the kernel owns `struct kw_cpu` and a
  `struct kw_regs` per LWP (`l_md.md_regs`), writes Sv48 page tables,
  calls `kw_run()` and handles the event it returns.
- **The host** (`js/core/kernel.ts`, `wasi.ts`, `jit.ts`, the devices).
  It knows imports, exports and `wasm_host_irqs`; `.agents/kernel.md`
  (Host interface, IRQs and time) and `kernel/devices.md` are the
  specification. The one host change pending: it reads `linux_banner`
  as the fingerprint and `_end` for the initrd check (this kernel
  exports `__heap_base`; `--initrd none` avoids the check).

## What changed: three mechanisms

usermode runs user code natively on the host CPU in the kernel's own
address space, protected by `mmap`/`mprotect`; traps arrive as signals;
LWPs switch with `ucontext`. The wasm port keeps usermode's structure and
replaces the mechanisms:

| Mechanism | usermode | `sys/arch/wasm` |
| --- | --- | --- |
| LWP switch | `makecontext`/`swapcontext` (`dev/cpu.c`) | JSPI: suspending import `wasm_switch_to`, promising export `ret_from_fork` (`locore.S`, `process.c`) |
| Trap delivery | `SIGSEGV`/`SIGILL`/`SIGALRM`/`SIGIO` handlers (`trap.c`) | the `kw_run()` return code (`trap.c`, milestone 3) |
| User memory | software pmap over host `mmap` | Sv48 page tables that kwemu walks (`pmap.c`, milestone 3) |
| Kernel memory | the host's address space | the direct map, `__HAVE_FLAT_KMEM` (below) |
| User ISA | the host's | AArch64 EL0 under kwemu |
| `copyin` | `memcpy` (shared address space) | software page-table walk with fault-in (milestone 3) |
| Host calls | `thunk_*` (~80 libc wrappers) | WASI preview 1 + `unkernel.*` imports (`wasi.c`) |

## Source layout

```
sys/arch/wasm/
  conf/      Makefile.wasm files.wasm std.wasm GENERIC majors.wasm
  include/   the MD headers (usermode's, adapted to 64-bit): param.h types.h
             vmparam.h pmap.h pcb.h proc.h cpu.h intr.h machdep.h kwbus.h ...;
             reg.h/mcontext.h/elf_machdep.h wrap <aarch64/...> with __aarch64__
             defined; kw_emu.h; std/ has limits.h, stdint.h, stdbool.h, float.h
             for compiler_rt and kw_emu.h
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
`uvm_md_init()`, `pmap_bootstrap()`, takes lwp0's u-area and the message
buffer from boot memory (both before `uvm_init()`: `pmap_steal_memory`
after it corrupts the free lists), then `kernmain()` (`init_main.c`'s
`main`, renamed with `-Dmain=kernmain`). lwp0's C stack is the linker's
(`--stack-first`, 64 KiB, below the data).

`wasi.c` wraps the preview 1 imports: pointers and sizes are `u32`, so
anything passed lives below 4 GiB (the image does; other buffers bounce).

| Host import | Used for |
| --- | --- |
| `clock_time_get` | timecounter (monotonic), TODR (realtime at boot) |
| `random_get` | entropy (not wired yet: "system needs entropy") |
| `fd_write` 1 / 2 | console / panic text |
| `fd_read` 0, `poll_oneoff` | console input (after IRQ 1, or a poll), `cpu_idle()` |
| `sched_yield` | the yield while user code is busy (milestone 3) |
| `proc_exit` | 0 power off, 1 halt, 2 reboot (`cpu_reboot`); a panic traps instead, so the host prints the wasm stack |
| `args_sizes_get`, `args_get` | boot arguments |
| `unkernel.wasm_switch_to` | LWP switch (suspending) |
| `unkernel.wasm_dump_stacktrace` | declared; the host's version gives only "Error" |

**Exports** the host reads: `_start`, `ret_from_fork`, the address
globals `wasm_host_irqs` and `__heap_base`, `__indirect_function_table`
(for kwemu's JIT). Not imported yet: the device imports (block, net),
`kw_host_jit_*`, `wasm_driver_console_size`. The host detects SMP by the
`wasm_cpu_start` import, which a UP module must not have.

**Idle**: `cpu_idle()` is a suspending `poll_oneoff` on stdin and the
next timer deadline, a second at most. A zero timeout never suspends, so
a kernel that waits for the console with zero-timeout polls spins and
the host's event loop (input, timers) never runs; `wasi_idle(-1)` polls
a second at a time for that reason.

## Memory

- **Kernel**: direct map only, virtual = physical = linear address,
  `phys_base` 0, RAM below 4 GiB (`--mem`). `physload` covers
  `[__heap_base rounded, memory end)`. No UVM kernel mappings exist
  beyond the direct map; a kernel access to any other address is a
  wasm trap or garbage.
- **`__HAVE_FLAT_KMEM`** (the MI patch to `uvm_km.c`, the counterpart of
  Linux's `vmalloc-flat`): `uvm_km_alloc` (wired and pageable),
  `uvm_km_kmem_alloc` (pools, kmem) return physically contiguous pages
  (`uvm_pglistalloc`) at their direct address and free them by page;
  `kernel_map` is a bookkeeping window above RAM (`VM_MIN_KERNEL_ADDRESS`
  = memory end, 8 GiB, `vmparam.h`) that only VA-only users take
  addresses from (`pager_map`, UBC's window, `genfs_directio`,
  `sosend_loan`, which `SOSEND_NO_LOAN` disables). Their
  `pmap_kenter_pa()` mappings go into a two-level table in `pmap.c`
  (2 MiB per second-level page) so that `pmap_extract`/`vtophys` give a
  driver the pages behind a `pager_map` address; the CPU must never
  dereference a window address. UBC uses the direct map (`ubc_direct`
  defaults to true under the option). Large contiguous allocations
  (64 KiB buffers, 256 KiB exec arguments) are a fragmentation risk to
  watch.
- **User pmap** (`pmap.c`): `pmap_create` allocates a zeroed Sv48 root
  table (direct-mapped) and `pmap_destroy` frees it; `pmap_enter` and
  friends panic on a user pmap (milestone 3). The plan is NetBSD's MI
  pmap (`uvm/pmap/pmap.c` with `PMAP_HWPAGEWALKER`, as riscv, with the
  Sv48 `XSEGSHIFT`) and riscv's `trap_pagefault_fixup()` for the A/D
  bits kwemu does not set; it was not needed to reach the root prompt.
- **kwemu state**: `kw_cpu_storage` (`KW_CPU_SIZE`) is not reserved yet;
  `kwemu.c` has the ABI check and stubs for a kernel without kwemu.

## LWPs and context switch

`process.c` + `locore.S`: `cpu_switchto(old, new)` sets `ci_curlwp`,
calls `wasm_arch_switch(prev, next, next_is_new, prev_dead)`, which saves
`__stack_pointer` in a wasm local around the suspending `wasm_switch_to`
(the C stack pointer is one global shared by every stack). A new LWP
(`pcb_new`, set by `cpu_lwp_fork`) is started by the host through the
promising export `ret_from_fork(prev, next)`, which points
`__stack_pointer` at the top of the LWP's u-area (`wasm_lwp_sp`) and
calls `wasm_lwp_start` → `lwp_startup(prev, l)` → `pcb_func(pcb_arg)`.
`oldlwp == NULL` (an exiting LWP) sets `prev_dead`. `curlwp` is
`cpu_info_store.ci_curlwp` (`__HAVE_CPU_CURLWP`); one `struct cpu_info`.
No kernel preemption (`kern_stub.c`'s `cpu_kpreempt_*`); `spl` is a
variable (`intr.c`). Kernel threads (pagedaemon, softints) run; the
`[ 1.0000030]` timestamps show `hardclock` ticking.

## Interrupts and time

`intr.c`: IRQs are bits in the exported word `wasm_host_irqs`, polled by
`wasm_poll_irqs()` (from idle; from the user-mode loop in milestone 3)
with handlers registered by `wasm_irq_establish(irq, fn, arg)`: console
1 (`kwcons`), net 2, block 3, sync 4. `dev/clock.c`: a one-shot deadline
against `clock_time_get(monotonic)`; `wasm_clock_poll()` runs
`hardclock()` once per elapsed tick (at most a second's worth), the
timecounter is the same clock in nanoseconds, the TODR the realtime
clock. `cpu_initclocks` arms the first deadline.

## Devices

`dev/kwbus.c` (`mainbus`) attaches `cpu0`, `kwcons0` and `clock0` by
type (`machine/kwbus.h`). `kwcons` is a tty on WASI stdio: output through
`fd_write`, input through IRQ 1 → softint → `fd_read` until empty, and
`cngetc` (the root-device prompt, DDB would) through `wasi_idle`. Not
there yet: `ld_kwblk` (`wasm_driver_block_*`, IRQ 3; the driver must
translate `b_data` per page with `vtophys` for `pager_map` addresses),
`if_kwnet`, window size (`wasm_driver_console_size`).

## What the MI patch changes and why (kernel/patches/netbsd/0001)

All under `#ifdef __wasm__` or `__HAVE_FLAT_KMEM`:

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
- **`kern_stub.c`**: the SA compat aliases are skipped (nothing declares
  them); **`kern_lock.c`**: `kernel_lock` is an alias with a complete
  type; **`libkern.h`**: `__LIBKERN_STRING_IMPL` lets the C `strlen.c`
  etc. not see the builtin macros (clang refuses to define
  `__builtin_strlen`).
- **`uvm_km.c`, `uvm_bio.c`**: `__HAVE_FLAT_KMEM` (Memory).
- Build-system facts worth knowing: `-D__NetBSD__ -D__ELF__` are needed
  (the triple is `wasm64-unknown-unknown`); config's unused-option check
  is an absolute `.equiv` symbol, which `Makefile.wasm`'s `.BEGIN` strips
  from the generated headers; `vers.c`'s ELF note is off (`NVFLAGS=-n`);
  `LIBKERN_ARCH=wasm` and `COMMON_MACHINE_ARCH=wasm` select the generic C
  libkern and `common/lib/libc` (the aarch64 assembly would be picked
  otherwise); `__builtin_return_address` is 0 (`machine/cdefs.h`).

## Milestones

1. **Link and banner** (done 2026-11-28): the MI tree compiles and links
   with stock wasm-ld; the copyright banner prints through `fd_write`.
2. **MI boot** (done 2026-11-28): autoconf, kernel threads, the clock,
   `fork1` of process 1, `cpu_rootconf`, the `root device:` prompt with a
   working console. `--mem 128`: "total memory = 128 MB, avail 116 MB".
3. **First user process**: link kwemu (`zig build`'s wasm64 library, as
   `kernel/build.sh` does for Linux), reserve `kw_cpu_storage`, the user
   pmap (MI pmap or a direct Sv48 implementation), `copy.c` (walk and
   fault in), the `kw_run` loop in `trap.c` with the event switch
   (syscall `x17`, carry flag, `ERESTART` as `pc -= 4`), `sendsig_siginfo`,
   `startlwp`/`md_child_return`. Then `/sbin/init` from an `md0` image
   (`MEMORY_DISK_IMAGE`, filled with `mdsetimage` or embedded) runs
   `/bin/sh` on `kwcons`.
4. **Disks and distro**: `ld_kwblk`, root on `ld0a` from a NetBSD image
   (FFS read-only, or `cd9660`), the lowered 32-bit module and a bundle.
5. **Network**, **ptrace**, **snapshots** (parking), **SMP**.

## Risks and open questions

- **Typed calls** are the systemic wasm incompatibility: any remaining
  cast of a function pointer to a different prototype traps when called.
  They show up one at a time as a `RuntimeError: null function or
  function signature mismatch` with a stack; each needs a typed stub.
- **Fragmentation**: every kernel allocation is physically contiguous.
- **`kw_emu.h`** is copied by hand into `sys/arch/wasm/include`; the Linux
  build's "copy and warn" step has no NetBSD equivalent yet.
- **License**: kwemu is GPL-2.0-or-later and will be linked into the
  kernel; the result is GPL-covered as a whole. Decide before publishing
  images.
- **Single stepping**: kwemu has no step mode; `PT_STEP` returns `EINVAL`.
- **The debug split**: `SYSTEM_LD_TAIL_DEBUG` is off (llvm-objcopy cannot
  split a wasm module), so `netbsd` carries its DWARF (23 MB); strip it
  for a bundle.

## FreeBSD

The same design applies with a `sys/wasm` machine directory, but
FreeBSD has no hosted-process port to start from and fewer MD layers to
imitate (`sys/riscv` is the closest for the pmap, which is per-arch
rather than MI). Expect the MD layer to be written from scratch:
`locore`, `machdep.c`, `pmap.c` (FreeBSD's riscv `pmap.c` is 5k lines
and Sv39/Sv48 selectable), `trap.c`, `vm_machdep.c`, `swtch` over JSPI,
the devices on `nexus`. Syscall convention: number in `x8`, arguments
`x0..x7`, error in the carry. The typed-call and alias lessons above
transfer directly.
