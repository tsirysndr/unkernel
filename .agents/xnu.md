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
  - `bsd/dev/wasm/kw_sandbox.c` is the "Sandbox" MAC policy: every
    sandbox syscall (sandbox_init, sandbox_check, ...) succeeds and
    allows. Without one they fail with ENOPOLICY, which launchd takes for
    a denial of the Mach lookups it checks, and configd crashes at start.
    It publishes the per-boot temporary file suffix
    (`security.mac.sandbox.sentinel`) that Security's `_amkrtemp` needs
    to create the MDS databases during securityd startup.
    It also registers the Mach message filter callbacks (labels nothing,
    allows every message): without them
    `mach_port_is_connection_for_service` is KERN_NOT_SUPPORTED, libxpc
    servers refuse every connection, and mDNSResponder reconnecting to
    configd in a loop starves the CPU (`ping host` never returns).
  - `iokit/Kernel/KWPlatformExpert.cpp` is the platform driver. It matches
    `unkernel,wasm`, brings the CPU up, publishes IORTC, and its
    haltRestart calls the host's exit.

## The kext bridge

Apple's closed arm64e kexts run too, from this Mac's own kernel
collection (the Preboot volume's `kernelcache` of the same XNU):
corecrypto, IOStorageFamily, APFS, AppleImage4, AppleFileSystemDriver
(it publishes the `boot-uuid-media` resource `rd=uuid` roots wait for)
and what they need.
`kernel/xnu.sh kc` packs them (`KC_KEXTS` picks the set, in dependency
order) into `vendor/build/xnu/kexts.kwkc`, which `kernel/xnu.sh boot`
attaches as the second disk (`KEXTS=0` leaves it out);
`bsd/dev/wasm/kw_kc.c` loads it before the root is mounted. The parts:

- **The pack** (`kernel/tools/xnu-kc.py`): the chosen kexts' segments,
  moved by whole pages (ADRPs that reach another segment of the kext are
  rewritten; a kext's own Mach-O header gets its new addresses, corecrypto
  finds its segments through it; APFS's packed pointers, a size in bits
  48-55 of a kernel address, are made canonical with `and x, x,
  #~(0xff<<48)` in place of arm64's `orr`, kernel addresses being small
  here), the chained fixups turned into rebases
  and binds by name (Apple's `config/*.exports` aliases applied), a stub
  slot per imported function that branches out of a kext land on, each
  kext's info dictionary, kmod_info and static initialisers, and the
  kexts' exports. The file is padded to 16 KiB blocks: the loader reads
  it through the buffer cache. corecrypto's integrity self-test hashes its
  code, which the pack changed: `fips_mode=64` (its own boot-arg) skips
  that test, every other self-test passes.
- **The runtime** (`osfmk/wasm/kw_kext.c`): a second `struct kw_cpu`,
  without the JIT (`kw_set_jit`: the JIT's host slots belong to one CPU
  per instance), on page tables that map all of memory at its own address
  (4 KiB pages: kwemu's, not XNU's 16 KiB), the kexts' code executable,
  the stub slots unmapped. A call out of a kext is a fetch fault: at a
  stub (an import), at a kernel function's table index (a pointer the
  kernel handed it, a vtable slot), or at the outermost return address. A
  misaligned pc is the same thing (an odd table index). Each thread that
  runs kext code gets a 256 KiB arm64 stack, shared by nested calls. A
  slice of 4 M instructions ends in `thread_block()`: the kernel's threads
  are cooperative, and a kext may wait for another one. The kext CPU runs
  at "EL1" as far as it can tell: TPIDR_EL1 is the thread, DAIF follows
  `ml_set_interrupts_enabled()`, cache and TLB maintenance is nothing.
- **The compiler plugin** (`kernel/tools/xnu-kwbridge.cpp`, built by
  `kernel/xnu.sh kernel` into `vendor/build/xnu/kwbridge.dylib` and used
  for every kernel and built-in kext object): every indirect call gets a
  range check (a target at or above `kw_kext_lo` is arm64 code and goes to
  `kw_kext_call()` with its arguments laid out by Darwin's arm64 rules),
  every external or address-taken function gets an entry that reads its
  arguments from arm64 registers and stack, and `kw_syms` records every
  function and global (name, address, entry). Variadic functions get
  manual entries (`kw_manual` in `kw_kext.c`: printf, panic, snprintf,
  IOLog, kprintf, `_os_log_internal`, devfs_make_node, sscanf): Darwin's
  arm64 puts variadic arguments on the stack. Names are looked up as they
  are, without leading underscores (`__bzero`), with one more
  (`_strlcpy`, `string.h`'s asm names), and the kexts' own exports after
  loading.
- **OSKext** (`libkern/c++/OSKext.cpp`, `kwInitBridged`,
  `kwStartBridged`): each kext becomes an OSKext as `load()` would make
  one, its constructors run, its classes register, its start routine runs
  and its personalities go to the catalogue. `mac_policy_register`
  accepts late policies on wasm (AppleImage4's), and
  `security.mac.img4.ignition_blob` is refused in `name2oid`: its handler
  waits on a gate a boot manifest would open.
- **Storage** (`iokit/Kernel/KWBlockStorageDevice.cpp`): the host's disks
  as IOBlockStorageDevices, from the kext's own abstract class (an
  instance made by hand with its constructor, a copy of its vtable with
  our functions in the fourteen pure virtual slots, numbered from the
  collection's `__ZTV20IOBlockStorageDevice`); a transfer goes by the
  buffer's physical segments (kernel addresses here), as mapping a
  descriptor of another map's pages, the root's first page-ins, faults
  forever through the device pager. IOStorageFamily publishes
  the IOMedia, `diskN` names them (kwblk's own nodes are `kwblkN`), the
  APFS container scheme publishes a container's volumes (`disk3`,
  `disk3s1` for a whole-disk container on the third disk), and
  `mount_apfs` mounts one. `rd=diskN` makes `IOFindBSDRoot` take the root
  from IOMedia, `rd=uuid boot-uuid=UUID` from the volume with that UUID;
  without them kwblk's is used as before. The root wait does not give up
  after its 60 s (the Recovery fallback needs NVRAM and a recovery
  system): the kexts' APFS takes longer than that on the software CPU.
  The termination actions have `IOWorkLoop::Action`'s exact type (the
  first terminated service, a failed probe, trapped on the cast before).
  kwblk's `d_psize`
  is the block size (`set_blocksize`), not the sector count: the reads of
  a small disk through the buffer cache came back displaced before.
- The device tree holds what AppleImage4 reads: `/chosen/manifest-
  properties`, `crypto-hash-method`, and an `/options` entry without
  NVRAM behind it; the platform expert leaves every node in the
  IODeviceTree plane (`deleteList`).

An APFS root: `sudo kernel/xnu.sh image-apfs` makes
`vendor/build/xnu/root-apfs.img` (`kernel/tools/xnu-rootfs.sh ... apfs`
as root: a container with the system volume and an empty Preboot volume,
the files root's as on macOS, the system volume's UUID in
`root-apfs.img.uuid`), and `ROOT=apfs kernel/xnu.sh boot` roots on it
through the kexts (`rd=uuid boot-uuid=`): the container mounts, the root
hash iBoot would forward is missing ("Need authenticator", the volume is
not sealed, so the live file system is mounted), launchd boots from it to
the login prompt, and writes reach the image (the nub answers the
driver's flushes, `doSynchronize` and `doSynchronizeCache`, with kwblk's).
The root is one flat volume, not macOS's System, Data and VM volume
group: the apfs_boot_util boot tasks (the mount phases) are stubbed, and
the image's volumes have ownership enabled while they are filled (an
image's default records every file as uid 99, and XNU maps a dyld cache
only when root owns it). PID 1's ignition (libignition, run by dyld in
every process 1) asks the root for its container's Preboot volume
(`fsctl` 'J' on `/`), fails on both roots, and dyld goes on without it;
the cryptex stage (an Image4-signed OS.dmg) is the open question after
that. `kw_init=PATH` runs another program as process 1 (a shell, for a
look around).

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
    waits on taskgated, taskgated's own exec included. An image with a
    signature blob is marked CS_SIGNED | CS_VALID there instead, as
    `csproc_get_blob` (csops: a process's entitlements, which
    SecTaskLoadEntitlements must get, or securityd aborts) requires.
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
  sudo and su; ttys), stubs for the fsck, BootCacheControl and
  apfs_boot_util boot tasks (launchd's boot waits forever on
  `BootCacheControl tag` without the BootCache kext; the mount phases
  want a System, Data and VM volume group), and the default user (`XNU_USER`,
  default `mac`, uid 501, in admin and wheel) with passwordless sudo
  through `/etc/sudoers.d`.
- The brew and port tools, with no packages: a shallow clone of
  /opt/homebrew, owned by the user, and MacPorts' base files.

hdiutil gives every file to the user who made the image, and cp cannot
set setuid bits. `kernel/tools/hfs-chown.py` rewrites owners and modes in
the catalog offline: everything goes to root, except what the manifest
(collected from the source files) says.

## The network

`bsd/dev/wasm/kwnet.c` is en0: the host's network through the four
imports the BSD ports' kwnet uses (`wasm_driver_net_init/send/rx_len/
recv`, frames for us on IRQ 2, drained by a thread into `ifnet_input`),
a legacy-model Ethernet ifnet on the kernel's own Ethernet family
functions, as `if_fake.c` builds one. The host's stack has fixed
addresses (js.md, Network), so launchd's `com.unkernel.network` job runs
`/usr/libexec/kw-network` (`kernel/tools/xnu-root/libexec`): en0 is
10.0.2.15/24, the default route 10.0.2.2, `/etc/resolv.conf` names
10.0.2.3; there is no DHCP client. configd runs, from its preferences
(`xnu-root/Library/Preferences/SystemConfiguration/preferences.plist`:
one manual service on en0; without them it makes a DHCP set and its
IPMonitor removes the default route) and only the network's plug-ins
(the built-in ones and IPConfiguration; PrinterNotifications crashed
it). Its IPConfiguration and InterfaceNamer wait for IOKit network
interfaces, which en0 is not, so kw-network publishes the service's
state (IPv4, DNS, en0's link) in the dynamic store once configd
answers; IPMonitor then publishes the DNS configuration (`scutil
--dns`) that libinfo and mDNSResponder resolve with. mDNSResponder
needs securityd at start (SecKeychainAddCallback: -50 without it) and
securityd the Security framework's bundle on disk and its own
entitlements (csops: CS_SIGNED, below); both are in the image. Device switch
entries kexts register are retyped (`cdevsw_add`, `bdevsw_add`): the
SDK's macros put `enodev()` in every slot, and `mmread`/`mmwrite` take
the three arguments the switch passes.

## SMP

`KW_SMP=1 kernel/xnu.sh kernel` builds the SMP kernel apart
(`vendor/build/xnu/obj-smp`: `-matomics`, shared memory, kwemu's SMP
build, 128-bit atomics under a lock, `kwkexts-smp.a`), and `CPUS=N
kernel/xnu.sh boot` runs it on N module instances of one memory (js.md).
One instance is one CPU: its wasm globals hold the current thread and
`struct kw_pcpu` (`osfmk/wasm/kw_machdep.h`: kwemu, DAIF, cpu_data, the
IRQ word, the idle state, the user pmap, the kext CPU, `in_user` and the
TLB request counters). `ml_parse_cpu_topology` (cpu.c) takes the count
from `wasm_cpu_count` (`cpus=N` caps it) before the zone and per-CPU
areas are sized; `kw_cpus_start` (bsd_init) starts the secondaries with
`wasm_cpu_start(cpu, idle)`, whose instance enters `kw_secondary_entry`
and runs its idle thread.

- Threads and stacks: a thread's wasm stack belongs to the host thread
  that made it (cswitch.c). A fresh start binds the thread to that CPU
  (`KW_TH_STAYS`, `bound_processor`) until a continuation drops the
  stack; `thread_bind_internal` (sched_prim.c) keeps a thread with a
  parked stack where it is whatever is asked, and `machine_stack_handoff`
  frees the old thread (`kw_stack_handed_off`). `machine_set_current_thread`
  gives the thread this CPU's cpu_data and per-CPU base (cpu_number()
  and PERCPU_GET go through the thread) and checks that no other CPU
  runs it (`kw_on_cpu`).
- Interrupts: a secondary's host serves only the clock, random,
  `fd_write`, yield, exit, the switch and the JIT; everything else (the
  disks, the network, the console's reads, poll) runs on CPU 0: kwblk and
  kwnet hand requests from other CPUs to their threads, which are bound
  to CPU 0. IPIs are bits 24 and up of the target's IRQ word with
  `memory.atomic.notify`; a secondary idles in `memory.atomic.wait32`
  on its word (intr.c), CPU 0 in the host's poll. `cause_ast_check`,
  `machine_signal_idle` and `machine_signal_idle_deferred` all send one:
  the scheduler's deferred wake (CONFIG_SCHED_DEFERRED_AST) is not
  optional, a no-op there stalls a woken thread until the next timer.
- The pmap (pmap.c) has one spin lock (preemption off while held, as the
  attribute functions are called with the page queues lock held in spin
  mode) over the tables, the PV lists and the page attributes, recursive;
  nothing blocks under it: table pages and PV entries come from a
  reserve the wrappers fill first (`kw_tables_reserve`), and a body
  that runs out returns `KERN_RESOURCE_SHORTAGE` for the wrapper to fill
  and retry (`kw_tables_short`). A user pmap change asks the other CPUs
  running it in user mode to flush (`kw_flush`: `tlb_req`, acknowledged
  at their next user entry, trap.c). The user loop's fault path takes the
  lock with interrupts on.
- The kext CPU is one per CPU (`kw_pcpu()->kcpu`), made when a kext first
  runs there, on the tables CPU 0 built.
- Found on the way, each a cross-CPU corruption that looked like
  something else: the port's `hw_lck_ticket_reserve_orig_allow_invalid`
  (stubs.c) took tickets by 1 where the fast path takes them by
  `HW_LCK_TICKET_LOCK_INCREMENT` (2 with CONFIG_PV_TICKET), so two
  waiters matched one ticket; the console buffer (pe_wasm.c) and the
  WASI scratch (wasi.c) were shared without a lock; LLVM's longjmp
  argument block (libc.c) was one for all CPUs; the per-CPU page queue
  heads (`vm_page_init_local_q`) were aligned to the cache line the
  port reports (16) where packed pointers need 64; the hang dump
  took locks from the switch path; and the mutex interlock's panic
  timeout (`lock_panic_timeout`, locks_arm.c: 0xc00000 ticks of a
  24 MHz timebase) read as 12.6 ms on the nanosecond timebase, where a
  CPU is a host thread the host may pause for longer (it is 2 s now;
  `LockTimeOut`, `TLockTimeOut` and `MutexSpin` are set in ns in cpu.c).
- Bring-up checks that stay, cheap: `hw_lock_unlock` of a lock the
  thread does not hold panics (locks.c), as does a thread set current on
  two CPUs (cswitch.c).

## Milestones

As of 2026-11-29 on one CPU, an M-series Mac host with 1 GiB of guest
memory:

- launchd runs its boot tasks, then starts syslogd and the console getty
  from the trimmed cache. The prompt comes in under 5 minutes.
- `mac` logs in without a password to zsh. `uname -a` gives Darwin 24.6.0
  arm64 and `sw_vers` macOS 15.6. `brew` and `port` are in
  /opt/homebrew/bin and /opt/local/bin.
- corecrypto's FIPS self-tests pass in user space.
- With the kexts (2026-11-29): nine closed kexts start, launchd boots
  to the login prompt (about 8 minutes), the disks are IOMedia (`rd=disk0`
  takes the root from one), and root mounts a volume of an APFS image on
  the third disk with `mount_apfs /dev/disk3s1 /Volumes`.
- Network (2026-11-29): en0 comes up on the host's stack; `ping
  10.0.2.2` answers in 0.3 ms, `dig example.com @10.0.2.3` and
  `nslookup example.com` resolve. On the APFS root (2026-11-30),
  `ping -c 2 www.google.com` resolves through mDNSResponder and receives
  both replies.
- On the APFS root (2026-11-29, `ROOT=apfs`, 2 GiB): the container
  mounts about 2 minutes in, launchd boots to the login prompt in about
  6 minutes, `mount` shows `/dev/disk1s1 on / (apfs, local, journaled)`,
  a file written and synced reads back, `sudo -n id` is root.
- SMP (2026-11-30, `CPUS=2 ROOT=apfs`): both CPUs come up
  (`hw.ncpu: 2`, `hw.activecpu: 2`), launchd boots to the login prompt
  in about 6 minutes, two `yes` processes run in parallel (one CPU each,
  `ps`), background jobs, ping and dig work.

## Running

```sh
kernel/xnu.sh all                  # sources, kernel, image
kernel/xnu.sh boot                 # multi-user to a console login: mac, no password
kernel/xnu.sh boot --append "kw_trace=2 kw_hang=60"
KW_SMP=1 kernel/xnu.sh kernel && CPUS=2 ROOT=apfs kernel/xnu.sh boot   # two CPUs
```

Boot args (`osfmk/wasm/trap.c`, `intr.c`):

- `-v` keeps the kernel's printf and IOLog on the console after launchd
  starts; without it they leave the console then (serial_general.c,
  `kw_printf_console`, cleared in `bsdinit_task`), as on a Mac's screen,
  and only the message buffer (`dmesg`, as root) has them. kprintf
  (`debug=0x8`) and panics are not affected.
- `kw_trace=1` logs exceptions. It exhausts Node's heap on long runs.
- `kw_trace=2` also logs syscalls with their paths.
- `kw_hang=SECONDS` dumps every thread with its user backtrace, and each
  processor's state, that long after boot (`debug=0x8` for the console to
  carry it); from idle or a user return, never from a switch. A panic of
  the SMP kernel prints the same dump.
- `kw_ktrace=1` logs every call a kext makes into the kernel, with the
  strings of lookup-like calls; `kw_ktrace_kext=STR` only from kexts whose
  bundle ID contains STR. `kw_ktrace=2` runs kexts one instruction at a
  time and keeps a trail for a fault.
- `kw_init=PATH` runs PATH as process 1 instead of launchd.
- `rd=diskN` takes the root from that IOMedia (the kexts loaded).
- Panics print their message straight to the host first
  (`DebuggerTrapWithState`), before the console path, which goes through
  indirect calls.

`vm_shared_region` prints the shared cache's slide under `kw_trace`.

## Known gaps

- sudo is not in macOS's /usr/bin as copied. It is setuid root and not
  readable by an ordinary user, so the image has its configuration but not
  the program.
- SMP is young (SMP above): two CPUs boot to login and run processes
  in parallel; more CPUs, long runs and the kext CPUs under load are
  untested, and the JIT's host slots are still one CPU's. A panic
  dumps every thread and processor (debug.c, `kw_dump_threads`), with
  the mutex wait each CPU is in and its MCS node (`kw_lck_site`,
  lock_mtx.c), for the next lock timeout.
- `IOWorkLoop::Action`s cast from member functions of fewer arguments
  (`OSMemberFunctionCast`) trap on wasm when run: `IOServicePM::
  gatedSerialize` (ioreg, `top`) takes the padding arguments now;
  `idleTimerExpired` and `settleTimerExpired` do not yet.
- securityd (for mDNSResponder) is young: it runs from the image's
  Security framework bundle and the MDS databases it builds at first
  start; the system keychain and `/var/db/SystemKey` are not copied.
- The kext CPU runs without the JIT (`kw_set_jit`): the host's slots
  are one CPU's per instance.
- `MEM` is 2048 by default: XNU sizes its kmem ranges from the memory
  (the data range was 25 MB at 1 GiB), and the loaded kexts need the
  room; at 1 GiB their mappings failed in launchd's exec.
