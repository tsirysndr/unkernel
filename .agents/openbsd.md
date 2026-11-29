# OpenBSD on wasm

OpenBSD 8.0-current's kernel built as one wasm64 module (`sys/arch/wasm`
in `vendor/src/openbsd`, branch `kw-wasm`), running on the same host as
the Linux, NetBSD and FreeBSD kernels (the SDK, `js/`), with kwemu linked
in for user space: unmodified OpenBSD/arm64 binaries from the 8.0 base
set. `kernel/openbsd.sh` builds it (src, tools, kernel, rootfs, image,
run, boot, export); `kernel/patches/openbsd/` is the durable record of the
branch. Read netbsd.md and freebsd.md first: the mechanisms are theirs,
this file says what OpenBSD needed differently.

## What is reused

- The host interface of the other kernels: WASI preview 1 for the console,
  clocks, random and the boot image (`wasi.c`); `unkernel.wasm_switch_to`
  (JSPI) for the task switch with `ret_from_fork` as the new stack's
  entry; `wasm_host_irqs` (bits: console 1, net 2, block 3); the kwblk and
  kwnet protocols (`kwd`, `kwnet`); `wasm_cpu_count` / `wasm_cpu_start` /
  `wasm_init_flag` and `kw_secondary_entry` for SMP.
- kwemu's contract (`include/kw_emu.h`, copied into
  `sys/arch/wasm/include` by `kernel/openbsd.sh kernel`): Sv48 tables the
  kernel writes and kwemu walks, events for syscalls, faults and the end
  of a slice. kwemu does not set the A and D bits: it faults, and
  `pmap_fault()` sets them.
- The arm64 user ABI, verbatim: `_types.h`, `signal.h`, `reg.h`, the
  sigcontext, the syscall convention (number in x8, result in x0, error in
  the carry, `pc += 8` over the two barriers after `svc`), the signal
  trampoline (`locore.S` carries OpenBSD/arm64's words so that
  `sigreturn(2)`'s `sigcoderet` check and `mi_syscall()`'s pin check
  hold), the device majors of `arch/arm64/arm64/conf.c` so that the base
  set's `MAKEDEV` nodes work (kwcons takes com's major 8, kwd sd's 4 and
  13), and `MACHINE "arm64"` / `MACHINE_ARCH "aarch64"` so that the
  base set's `uname -m` and `hw.machine` consumers agree.

## Layout

```
sys/arch/wasm/
  conf/      GENERIC, GENERIC.MP (option MULTIPROCESSOR), files.wasm, Makefile.wasm
  include/   cpu.h (cpu_info, curcpu() as a wasm global), intr.h (IPLs, IRQ and IPI
             numbers), pmap.h/pte.h (Sv48), vmparam.h (__HAVE_PMAP_DIRECT,
             __HAVE_FLAT_KMEM), proc.h (__HAVE_PROC_STUCK), param.h
             (__HAVE_RD_DYNAMIC_IMAGE), machdep.h (the port's own interfaces),
             the arm64 ABI headers, std/stdint.h for kw_emu.h
  wasm/      machdep.c (boot, cpu_startup, idle, boot(), setregs), locore.S (curcpu
             global, the JSPI switch, ret_from_fork, kw_secondary_entry, sigcode),
             process.c (cpu_switchto, cpu_fork), trap.c (the user loop: kw_run and
             its events, syscalls, faults, ASTs), sig_machdep.c, process_machdep.c,
             pmap.c, copy.c, intr.c (spl, soft interrupts, the IRQ poll, IPIs),
             kwemu.c, wasi.c, conf.c, autoconf.c, mem.c, disksubr.c, vm_machdep.c
  dev/       kwbus.c (mainbus), cpu.c (CPUs, SMP bring-up, IPIs), clock.c (clockintr
             on the host's monotonic clock, timecounter, TODR), kwcons.c (console tty),
             kwd.c (host disks), if_kwnet.c (host network)
```

`config(8)` is OpenBSD's, built for the host with two shims
(`kernel/tools/openbsd-config-compat.*`); the `-e` mode (editing a kernel
binary) is left out. `makefs(8)` is OpenBSD's too, FFS only, with shims
for `pledge`, `unveil`, `scan_scaled` and `srandom_deterministic`
(`kernel/tools/openbsd-makefs-compat.*`); the port adds `-F specfile`
(owners, modes, device nodes and symbolic links, as the host user cannot
`chown` or `mknod`), and fixes two bugs that OpenBSD's `fsck` and kernel
caught: the `rdroot` disklabel left `d_nsectors` 0 (the kernel refused
the disk) and FFS2 superblocks left `fs_cpg` 0 (`fsck` said "CPG OUT OF
RANGE"). The disks are FFS2 with `rdroot` labels (partition a over the
whole image; `minfree=0`, which `rdroot` requires).
`kernel/tools/openbsd-spec.py` writes the spec: owners and modes from the
set's tarballs, and the `/dev` nodes with the arm64 majors.

## The MI patch and why

Each item is one patch in `kernel/patches/openbsd/`, after the machine
directory.

- **Typed indirect calls.** Wasm traps on a call through a pointer whose
  signature differs from the callee's. `sys/conf.h` filled unused device
  switch entries with `enodev`/`nullop`/`enxio` cast to each type:
  replaced by typed defaults in `kern/subr_xxx.c` (`enodev_read`,
  `enxio_open`, ...); likewise `tty_conf.c`'s defunct line disciplines
  and tmpfs's unsupported vfsops. `uvm_device.c` compared `d_mmap`
  against the casts: it compares against `enodev_mmap` now.
  `-Wcast-function-type-strict` over the whole build lists what remains:
  seven casts between pointer-typed arguments, which wasm sees as the
  same `i64`.
- **Flat kernel memory** (`__HAVE_FLAT_KMEM`, vmparam.h). The kernel's
  own accesses are not translated, so a kernel virtual address must be
  the page's address. `km_alloc()` returns contiguous pages at their
  direct address for every mode (pageable and VA-only ones too; `km_free`
  frees them); `uvm_pagealloc_multi()` allocates a buffer's pages
  contiguously, and `vfs_biomem.c` makes `b_data` their address (the kva
  slots stay as a count); exec's sigcode and timekeep pages are written
  at their direct address (`kern_exec.c`); `malloc(9)` accounts every
  page of memory (`kmemusage` indexed by physical page, `kern_malloc.c`);
  `rnd.c`'s `_rs_clearseed` zeroes the seed in place. `uvm_io()`, which
  reads another process's memory for `sysctl(KERN_PROC_ARGS)` and
  `ptrace(2)`, copies through the target pages' direct addresses, faulting
  them in through the target's map; `kbind(2)` writes the page itself.
  Both mattered: with the original code they returned errors, and libkvm
  then doubled its buffer until `malloc` failed (`pgrep -f`, used by
  `rc.d`'s `rc_check`, took 40 000 page faults and hundreds of MB), and
  ld.so's lazy binding made a syscall per call (a user-bound benchmark
  spent 90 % of its time in the kernel).
  `pmap_kenter_pa()` of another page at a kernel address copies the page
  in and `pmap_kremove()` copies it back (`pvh_flat`); a mapping at an
  address beyond memory (uvm objects wired into kernel_map) is recorded
  for `pmap_extract()` only.
- **`rd(4)`'s image** (`__HAVE_RD_DYNAMIC_IMAGE`, param.h): `rd_root_image`
  and `rd_root_size` are variables the machine sets from the host's
  initrd instead of a patched array.
- **Processes that cannot move** (`__HAVE_PROC_STUCK`, proc.h). A
  process's kernel context is a wasm stack of the host thread of the CPU
  it first ran on: `setrunqueue()`, `sched_choosecpu()` and
  `sched_steal_proc()` keep it there (`PROC_STUCK_CPU`), kernel threads
  start on the primary (the host's devices are there, and the ones that
  peg themselves want it), `sched_peg_curproc()` to another CPU stays
  where it is, and `sched_barrier()` / `smr_grace_wait()`, which run a
  pegged process on each CPU, instead wait until the CPU switched, idles
  or is halted (`sched_quiesce()`, `sched_cpu_idle()`, `spc_nswitch`),
  kicking it: `reboot(2)` halts the secondaries before `boot()`, whose
  `smr_flush()` waits for them.

## The machine layer

- **Boot** (`machdep.c`): the host enters the exported `_start`; it seeds
  `.openbsd.randomdata` (the RNG pools and the stack-protector guard) from
  the host's `random_get`, lays out memory after `__heap_base` (proc0's
  u-area, the message buffer, the root image), hands the rest to
  `uvm_page_physload()`, and calls `main()`. `pmap_steal_memory()`
  serves the boot allocations (`PMAP_STEAL_MEMORY`).
- **Switch** (`process.c`, `locore.S`): `cpu_switchto(old, new)` parks
  old's wasm stack and resumes new's through `wasm_switch_to`; a new
  process gets a fresh stack through `ret_from_fork`, which runs
  `proc_trampoline_mi()` and the fork's function on the u-area's C stack,
  then the user loop. `old == NULL` (an exiting process) frees the stack.
- **User mode** (`trap.c`): `kw_run()` until an event; syscalls as
  arm64's `svc_handler`, faults as `udata_abort` (`pmap_fault()` for the
  A/D bits first), the AST after each return as arm64's `ast()`. A slice
  is 200 000 instructions; its end polls the clock and IRQs and yields to
  the host every 20 ms.
- **Interrupts** (`intr.c`): nothing interrupts kernel code. The kernel
  polls each CPU's word of pending bits at idle, at the end of a user
  slice, in spin loops (`CPU_BUSY_CYCLE`) and every 256th `spllower()`,
  and runs each IRQ's handler at its IPL if the spl level is below it,
  else holds it (`ci_ideferred`) until the level drops. Soft interrupts
  are MI (`__USE_MI_SOFTINTR`); the pending bits and their dispatch on
  `spllower` are here. The clock (`clockintr(9)`) is a per-CPU deadline
  checked by the poll; the idle loop sleeps in the host until it.
- **pmap** (`pmap.c`): Sv48 tables with pv lists; one mutex. Range
  operations skip a missing table's whole span (2 MiB, 1 GiB, 512 GiB):
  address-space randomization gives huge sparse ranges, and stepping
  through them took minutes. After a change, kwemu's TLB is flushed on
  the CPU that has the pmap loaded; other CPUs get `ci_tlb_req`, and one
  inside `kw_run` with it is kicked and waited for.
- **copyin/copyout** (`copy.c`): a user address is resolved through the
  process's tables (`pmap_user_lookup`), faulting pages in, as arm64's
  `PMAP_CHECK_COPYIN`-less ports do.
- **SMP** (`dev/cpu.c`, `GENERIC.MP`): each CPU is another instance of the
  module on the shared memory; `curcpu()` is a wasm global. Secondaries
  are attached at `cpu*` and started by `cpu_boot_secondary_processors()`;
  each sets up its kwemu on itself (the JIT is per instance), starts its
  clock and enters `sched_toidle()`. IPIs are bits 24 and up of a CPU's
  word, with `memory.atomic.notify`; `cpu_kick` / `cpu_unidle` send one.
  The host's devices are served on CPU 0 only: `kwd` and `kwnet` hand
  requests started elsewhere to a task on `systq`, whose thread runs
  there. The kernel lock and mutexes are the MI ones (`__USE_MI_MPLOCK`,
  `__USE_MI_MUTEX`) on wasm atomics.

## Milestones

Reached (2026-11-28): builds and links; boots to the root prompt; single
user from an rd image of `/bin` and `/sbin`; multi-user from an FFS2
disk of the base set to a console login in 15–35 s (first boot generates
the SSH host keys); networking with `dhcpleased` and `resolvd` on the
host's stack (ping, HTTP); GENERIC.MP on N CPUs. The `image` step
installs `IMAGE_PKGS` (default `neofetch`, which brings bash) with
`pkg_add` in one boot of the fresh image (`/etc/installurl` names the
mirror, so `pkg_add NAME` works in the guest too), and root's `.profile`
runs neofetch at login.

Measured (2026-11-29, Node 24, an M-series Mac under load, so by the
host CPU time of the kernel's node process rather than wall time; one
`awk` loop of 3M iterations, JIT on, multi-user, 1 CPU): OpenBSD 7 s
against FreeBSD 5–6 s for the same command, because OpenBSD's `awk`
executes 3.14 G instructions where FreeBSD's executes 2.19 G (kwemu's
`icount`, exec to exit): the same speed per instruction, 1.4× the
instructions. The difference is user space's: OpenBSD's binaries carry
retguard, PAC, BTI and the stack protector in every function (`awk`
20250116 against FreeBSD's 20250804), and the samples fall in `awk`'s
own interpreter loop, not in libc. The SMP kernel boots and runs the
same on 2 and 4 CPUs; its scaling is not measured yet.

## Running

```sh
kernel/openbsd.sh all                 # src, tools, kernel, rootfs, image
kernel/openbsd.sh run                 # single user from root.fs (RETURN for sh)
kernel/openbsd.sh boot --snapshot     # multi-user from openbsd.img; root has no password
CPUS=4 kernel/openbsd.sh boot         # GENERIC.MP on 4 CPUs
MEM=512 kernel/openbsd.sh boot        # memory in MiB (default 1024)
```

`image` stages the base set on a case-sensitive APFS sparse image
(`hdiutil`): the set has names that differ in case only. The image's
`rc.conf.local` turns off `library_aslr` (relinking libc at boot would
take minutes), `pf`, `sshd`, `smtpd`, `sndiod` and `ntpd`.

## Known gaps

- On GENERIC.MP a mutex wakeup is lost now and then: a waiter in
  `mtx_enter()`'s parked wait keeps spinning on a free lock. The cause is
  open (the waiter's entry was not in its parking bucket when dumped);
  `MTX_WAIT_RECHECK` (machine/mutex.h) makes the waiter retry a free
  lock every 64 k spins, which turns the hang into a stall.

- `ptrace(2)` writes to read-only text (`UVM_IO_FIXPROT`) fail with
  `EFAULT`; single-stepping is not supported (kwemu has none).
- No `ksyms`, no `/bsd` in the image: `kvm_mkdb` and `savecore`
  complain at boot.
- `carp` is not in the kernel: `ifconfig` complains at boot.
