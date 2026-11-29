# FreeBSD on unkernel

A FreeBSD kernel compiled to wasm that runs on unkernel's stack: kwemu for
user space, the `js/` host, the same pipeline as NetBSD (netbsd.md). The
source is a FreeBSD tree (`vendor/src/freebsd`, sparse, branch `kw-wasm`
from main 44de1df2a033, 16.0-CURRENT) with `kernel/patches/freebsd/`
applied: machine-independent patches and the new `sys/wasm` machine.
`kernel/freebsd.sh` clones, builds config(8), kwemu, the kernel and the
root file systems, and boots them.

State (2026-11-28): `kernel/freebsd.sh boot` boots GENERIC (the lowered
32-bit module) on the SDK host multi-user from a 2 GiB UFS1 disk (room for pkg: it caps a catalogue entry at half the free space) of
FreeBSD 15.1/arm64's base set (`kwblk0`): `/etc/rc` runs (fsck, devd,
syslogd, motd), getty prints `login:` on the console, root logs in
without a password (and sees neofetch, from root's `.profile`), and
`shutdown -p now` powers off (exit 0); writes persist across boots. The
`image` step installs `IMAGE_PKGS` (default `neofetch`, which brings
bash) with `pkg install` in one boot of the fresh image, which also
bootstraps pkg. The kernel has `COMPAT_FREEBSD11` to `15` for the base
set's tools (neofetch's memory code reads `vm.stats.vm.v_cache_count`,
a compatibility sysctl, and bash aborts the script on the empty value
without it) and `hw.model` (what neofetch and top print as the CPU). rc configures `kwnet0` by DHCP from the host's
stack (10.0.2.15/24, gateway 10.0.2.2, DNS 10.0.2.3): `ping`, DNS
(`host`) and HTTP and HTTPS (`fetch`) work through the CLI's default
backend. `kernel/freebsd.sh run` boots single-user from the
rescue set on md0 instead. Checked by hand: `uname -a`, `ps`, `top`,
`awk`, `df`, `mount`, `sysctl`, `date` (the host's time), writes (a 4 MiB
`dd` with the right MD5), pipes, `sleep`, `kill`, signal handlers.
`freebsd-version -k` finds no kernel (there is no `/boot/kernel`). Not
there yet: a bundle. With `CPUS=N` the GENERIC_MP kernel runs user
processes on N CPUs (2, 4 and 8 tried; SMP).

## Building and running

```sh
kernel/netbsd.sh src tools      # once: NetBSD's makefs, for the root image
kernel/freebsd.sh all           # src, tools (config), kernel, rootfs, image
kernel/freebsd.sh boot          # multi-user from freebsd.img; root, no password
kernel/freebsd.sh run           # single user; RETURN at init's prompt
CPUS=4 kernel/freebsd.sh boot   # the same on 4 CPUs (GENERIC_MP)
MEM=512 kernel/freebsd.sh boot  # memory in MiB (default 1024; pkg needs more than 256)
kernel/freebsd.sh export        # after committing on kw-wasm
```

`kernel` runs `zig build -Dkwemu-jit=true`, copies `include/kw_emu.h`,
generates `sys/wasm/include/atomic.h` (`kernel/tools/freebsd-atomic.py`),
runs config(8) and FreeBSD's make with `share/mk` through Homebrew's
`bmake` (MACHINE=wasm MACHINE_ARCH=wasm64 MACHINE_CPUARCH=wasm), and
lowers `compile/GENERIC/kernel` with wasm-opt like the other kernels.
`rootfs` takes `/rescue`, and uname(1) with ld-elf.so.1, libc and libsys
(the one dynamic program, for checks), from base.txz (SHA-256 pinned) and
writes UFS1
with 4 KiB blocks and fragments (Memory) with NetBSD's makefs, whose
`version=2` writes NetBSD's own UFS2 variant, which FreeBSD rejects.
`image` writes the whole base set the same way to `freebsd.img`, with an
`rc.conf` (hostname, no sendmail, cron or dumps, `SYNCDHCP` on
`kwnet0`: with plain `DHCP` rc waits for devd's link event, which came
before devd started), an `fstab` (root on
`/dev/kwblk0`, tmpfs on `/tmp`) and a getty on `console`. Owners, modes
and flags come from the tarball (the spec), not the staging directory;
macOS folds case, so the few man page links whose names differ only in
case are missing.

Two wrappers in `sys/wasm/conf` make FreeBSD's build work for wasm:
`cc-wasm` (clang for wasm64, minus the `-fcommon` that `kern.post.mk`
gives genassym.c: wasm has no common symbols, and LLVM's wasm backend
crashes on them) and `genassym-nm` (`kern/genassym.sh` and `genoffset.sh`
read the sizes of common symbols; it prints the data symbols that way).
`Makefile.wasm` defines `__FreeBSD__` (the target is
wasm64-unknown-unknown) and links with wasm-ld instead of the ELF
linker script.

## What is reused and what changed

Reused as for NetBSD: kwemu through `kw_emu.h` (ABI 5), the host (WASI
preview 1, `unkernel.wasm_switch_to`, `ret_from_fork`, `wasm_host_irqs`,
the JIT imports), the lowering. User space is FreeBSD/arm64's ABI on
kwemu's register file: the sysentvec, ELF brand and `ld-elf.so.1`,
`struct reg`/`mcontext`/signal frames, the signal trampoline (its A64
words in `exec_machdep.c`), syscalls with the number in x8 and the error
in the carry, `hw.machine`/`machine_arch` `arm64`/`aarch64`. FreeBSD has
no hosted machine to start from; `sys/wasm` follows riscv's layout and
the NetBSD port's mechanisms:

| | `sys/wasm` |
| --- | --- |
| Thread switch | JSPI: `cpu_switch` hands the old thread's lock over and parks its wasm stack (`swtch.c`, `locore.S`); a new thread starts in `ret_from_fork`, runs `fork_exit()` on its kernel stack, then the user loop |
| curthread | `pc_curthread` of the pcpu in a wasm global (`wasm_get_pcpu`, per instance) |
| Traps | the `kw_run()` event (`trap.c`): MI `subr_syscall.c`, `vm_fault_trap`, `trapsignal`, ASTs at every return |
| User memory | Sv48 page tables kwemu walks, with pv lists and A/D set on fault (`pmap.c`) |
| Kernel memory | flat: the direct addresses of contiguous pages (`VM_FLAT_KMEM`, below) |
| Interrupts | bits in the host's word, polled at idle and slice ends (`intr.c`); `intr_disable` defers the poll |
| Time | an event timer and a timecounter on the host's monotonic clock, the host's realtime clock as RTC (`dev/clock.c`) |
| Console | `kwcons`: a tty on WASI stdio, input on IRQ 1 through a swi (`dev/kwcons.c`) |
| Disks | `kwblk`: GEOM `disk(9)` on the host's block protocol (as NetBSD's `ld_kwblk`), unmapped bios as page segments, completions on IRQ 3 through a swi (`dev/kwblk.c`) |
| Network | `kwnet`: an Ethernet interface on the host's frame protocol (as NetBSD's `kwnet`), frames copied out on transmit, received ones on IRQ 2 through a swi into `if_input` (`dev/if_kwnet.c`); GENERIC has INET, INET6, ether and bpf |
| Boot | `_start`: pcpu, boot arguments (flags, kenv), made-up loader metadata (the initrd as `md_image`, 4 KiB of host entropy as `boot_entropy_platform`), physmem, proc0, `mi_startup()` |

## Memory (VM_FLAT_KMEM)

Kernel accesses are not translated: physical = linear address, the direct
map is the identity, and `kernel_map` (8-16 GiB, `vmparam.h`) is
bookkeeping that must never be dereferenced (in the lowered 32-bit module
such an address wraps into the kernel's own data). The MI patch
`vm: flat kernel memory`:

- `kva_alloc`, `kmem_malloc`, `kmem_alloc_attr`/`contig`,
  `kmap_alloc_wait` (exec arguments), kernel stacks and pipe buffers are
  the direct addresses of contiguous wired pages (`kmem_flat_alloc`);
  `kva_alloc_va` keeps an address-only range (the clean map).
- `pmap_qenter`/`pmap_kenter` of other pages into such memory copy them
  in and remember them (`md.pv_flat`); `pmap_qremove` copies them back:
  right for the temporary I/O mappings (pagers, physio, md, UMA's
  reserved KVA). The shared page uses its direct address (kernel writes
  must reach the page).
- Buffer cache: a one-page buffer's `b_data` is its page (coherent with
  every other view); a larger one bounces through `b_flatbuf`, filled
  from the pages when mapped or taken from the cache, copied back when
  released, written, or read into (`vfs_bio.c`). Cluster I/O is off.
  4 KiB file system blocks keep almost every buffer one page.
- `MAXPHYS` is 128 KiB: each pager buffer's KVA is real memory.

## Typed calls

wasm traps on an indirect call whose function type differs from the
pointer's; other machines ignore surplus or missing arguments. The MI
patch `sys: call functions through pointers of their own type` fixes
what this kernel calls: SYSINITs taking `(void)`, shutdown handlers,
`kproc_desc`/`kthread_desc` functions (`void (void)` run through a
trampoline), kobj methods without a DEFAULT (`makeobjops.awk` emits a
typed `kobj_error_method` per method), the default cdevsw methods, and,
without ifuncs, the scheduler shim. `kernel/tools` has no scanner yet;
the ones used (SYSINIT, EVENTHANDLER, kproc targets against their
definitions) found the rest. A new trap of this kind: boot with
`debug.verbose_sysinit=1` on a kernel with `options VERBOSE_SYSINIT=0`,
or print the pointer, and look the table index up with
`wasm-objdump -x -j Elem compile/GENERIC/kernel`.

## Milestones

1. Done: config(8) and the kernel build on macOS, the module links.
2. Done: boot to `mountroot>` (VM, clock, console, kernel threads).
3. Done: single user from the rescue set on md0.
4. Done: the host's disks (`kwblk`) and multi-user from the base set.
5. Done: the network (`kwnet`), DHCP at boot.
6. Done: SMP (GENERIC_MP).

## SMP

`GENERIC_MP` (`options SMP`, `makeoptions KW_SMP=1`) links with shared
memory and wasm atomics and kwemu built with atomics
(`vendor/build/kwemu-smp`); GENERIC stays uniprocessor (the host knows
an SMP kernel by its `wasm_cpu_start` import). The model is the Linux and
NetBSD ports' (netbsd.md, SMP), on FreeBSD's MP interface
(`mp_machdep.c`):

- **Bring-up**: `cpu_mp_setmaxid` takes the host's `wasm_cpu_count()`
  (`--cpus N`, at most MAXCPU 32 and `hw.ncpu`). `cpu_mp_start`
  (SI_SUB_CPU) gives each AP its pcpu, dpcpu, a boot stack and its kwemu
  state (9 MiB) and calls `wasm_cpu_start(cpu, pcpu)`; the new instance
  enters `kw_secondary_entry(pcpu)`, sets its pcpu global and kwemu, and
  waits (`memory.atomic.wait32`) for `release_aps` (SI_SUB_SMP), then
  runs `sched_init_ap`, `cpu_initclocks_ap` and `sched_ap_entry`, whose
  `cpu_throw(NULL, ...)` leaves the boot stack (named by the pcpu) for
  the idle thread's. `_start` keeps the page of
  `__wasm_init_memory_flag` (the host's `wasm_init_flag()`) out of the
  allocator.
- **Threads stay on the CPU of their first run.** `wasm_thread_start`
  sets `td_md.md_stuck`; `SCHED_MD_STUCK` (machine/proc.h) makes ULE
  never migrate such a thread, and `sched_bind()` of one to another CPU
  binds it where it is (the per-CPU work of epoch, quiesce, UMA and VM
  drains, and the reboot's move to CPU 0, is then done on this CPU).
  Placement when a thread is added the first time is ULE's own. `td_md`
  is neither copied nor zeroed at fork: `cpu_fork` resets the flag, or a
  recycled thread structure kept a dead thread's and every new process
  stayed on its parent's CPU.
- **Interrupts and IPIs**: each CPU has a pending word on a cache line of
  its own (`wasm_cpu_irq_words`; CPU 0's is `wasm_host_irqs`, where the
  host's device bits arrive). IPIs are bits 24 and up, set atomically and
  `memory.atomic.notify`d (AST, PREEMPT, STOP, RENDEZVOUS, STOP_HARD,
  HARDCLOCK; STOP is bit 26, the host's `KW_IPI_STOP`, with which it stops
  CPU 0 when another CPU's instance exits); they are taken at idle, slice
  ends and in `cpu_spinwait()` loops when interrupts are on. A stopped
  CPU 0 idles through the host (`wasi_idle`), whose thread the other CPUs'
  output and exit go through. Secondaries idle in
  `memory.atomic.wait32` on their word up to their clock deadline; CPU 0
  idles in `poll_oneoff`, which its host ends when the word changes.
- **TLB shootdown** (`pmap_flush`): after a change to a pmap, every other
  CPU with it loaded gets `pc_tlb_req` incremented, and one inside
  `kw_run` with it (`pc_user_pmap`) is kicked and waited for; the user
  loop sets `pc_user_pmap` before it looks at `pc_tlb_req`.
- **Devices on CPU 0**: a secondary's host serves only the clocks,
  `random_get`, `fd_write`, `sched_yield`, `proc_exit`, the task switch
  and the JIT. The drivers' software interrupts are bound to CPU 0
  before their first run (`wasm_swi_add_cpu0`); a disk request or a
  transmit started on another CPU is queued for them.

Measured (2026-11-28, Node 24, an M-series Mac with 4 performance and 6
efficiency cores; `/usr/bin/time -p` of parallel `awk` loops of 3M
iterations, JIT on, multi-user):

| Jobs | 1 CPU | 2 CPUs | 4 CPUs | 8 CPUs |
| --- | --- | --- | --- | --- |
| 4 | 8.77 s | 4.89 s | 2.79 s | |
| 8 | 17.79 s | | | 6.86 s |

User time spreads evenly (`kern.cp_times`). Past 4 CPUs the JIT's V8
tier-up and the host limit scaling, as for NetBSD (netbsd.md, Why the
JIT scales less).

## Risks and open questions

- Multi-page buffers bounce: a write through `mmap` while the buffer is
  held can be lost when the buffer is copied back. 4 KiB blocks avoid
  them; larger block sizes need a better scheme.
- A read into a one-page buffer whose page is already valid (bogus page
  substitution) lands in the page itself.
- License: kwemu is GPL-2.0-or-later and linked in; the module is
  GPL-covered as a whole.
