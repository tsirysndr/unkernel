# ZFS

OpenZFS built into the kernel (`CONFIG_ZFS=y`), as an option of the build:
`KW_ZFS=1 kernel/build.sh kernel` (then `smp`). The default kernels have no
ZFS: it adds about 2.9 MB raw and 1.0 MB gzip to the module (below).

## Build

- **Source**: OpenZFS master by exact commit (`ZFS_COMMIT` in build.sh;
  its `META` says `Linux-Maximum: 7.3`, the releases stop at 7.2) in
  `vendor/src/zfs`, branch `kw` = that commit plus `kernel/patches/zfs/`
  applied in the order of its `series` (`prepare_zfs_tree`, like the kernel
  tree). `ZSRC=dir` names another tree. Export commits with `kernel/build.sh
  zfs-patches` (`kernel/tools/export-patches.sh`, as the kernel series).
- **Into the kernel tree** (`build_zfs`): OpenZFS's `configure
  --with-config=kernel --enable-linux-builtin --disable-zcp` against the UP
  kernel's output (`KOUT`, configured and `make prepare`d: build.sh does that
  first, with `CONFIG_ZFS` dropped by Kconfig while `fs/zfs` has no tree, then
  configures again), with `KERNEL_ARCH=wasm`, the fake-llvm wrapper as
  `KERNEL_LLVM` and `REAL_LLVM` in the environment; it compiles some two
  hundred tests of the kernel's API as Kbuild objects (about a minute). Then
  `module/` is copied to `$KSRC/fs/zfs`, `include/` to `$KSRC/include/zfs`
  with `zfs_config.h` (what OpenZFS's copy-builtin does; `cp -Rp`, so Kbuild
  rebuilds only what changed). A stamp in `KOUT` (`.kw-zfs`: the ZFS tree,
  the kernel tree, `.config`) skips it when nothing changed. The copies are
  untracked files of the kernel tree (they count in the build id); `rm -rf
  $KSRC/fs/zfs` forces a redo. The SMP kernel takes the copy configured
  against the UP one (`kernel` before `smp`).
- **Kernel side**: the generic patch `fs: hook for an OpenZFS tree built in
  as fs/zfs` sources `fs/zfs/Kconfig` (a stub the series carries: `config
  ZFS`, selects `ZLIB_INFLATE` and `ZLIB_DEFLATE`, which have no prompt and
  cannot be set from a fragment) and adds `obj-$(CONFIG_ZFS) += zfs/`;
  without the tree the option builds nothing. The fragment
  `arch/wasm/configs/kw_zfs.config` (`CONFIG_ZFS=y`) is merged over
  `kw_defconfig` with `KW_ZFS=1` and checked like the others (config.md).
- **The ZFS patches** (`kernel/patches/zfs/`):
  - `isa_defs`: a WebAssembly branch in the Linux SPL's `isa_defs.h`
    (wasm64 is LP64, wasm32 ILP32, little endian); it had `#error
    "Unsupported ISA type"`. Everything else is generic C already: no SIMD
    (`kfpu_allowed()` is 0: fletcher, RAID-Z, SHA, BLAKE3 and AES run their
    generic implementations), no assembly (channel programs are off:
    `--disable-zcp`, as Lua's `setjmp` is per-arch assembly and wasm has
    none; `zfs program` is unavailable).
  - `Linux: park points for unkernel's task parking`: ZFS's kernel threads
    need a park point (parking.md) or every cycle fails naming the first of
    them. The patch gives one to the taskq workers (the loop split from the
    thread's setup into `taskq_thread_loop()`, the resume function), the
    zthrs, the dbuf eviction thread, a pool's txg sync and quiesce threads
    (in `txg_thread_wait()`: both keep their state in `tx_state_t` and start
    their loops over from it), its mmp thread (which runs with multihost off
    too, and starts over as after an import) and the L2ARC feed thread.
    `kw_park_pending()`
    and `kw_park_point()` come from the SPL's `sys/thread.h` under
    `CONFIG_KW_PARK` (`HAVE_KW_PARK`) and are nothing elsewhere
    (`zfs_context.h`), so the patch builds on other kernels and in user
    space. Not covered: the threads of an operation in progress
    (`spa_async`, a scrub, an expansion); a cycle while one runs fails with
    EBUSY naming it (`cat /proc/kwpark`).
- OpenZFS's configure needs autoconf, automake, libtool and gettext on the
  host (`autogen.sh` runs once).

## Guest side

The images carry no ZFS tools; Alpine's main repository has `zfs` 2.4.4
(the user-space side of the same major, ioctl-compatible with the kernel's
2.4.99), which `apk add zfs` installs, or the first `zpool`/`zfs` command
does (guest.md, Command not found). Disks: `zpool create tank /dev/wdb` on a
`--disk` image (wda is the distro image). Checked 2026-11-29 on Alpine:
create, dataset, write, `zpool export`, `zpool import`, read back.

## Numbers

Measured 2026-11-29, UP kernel, the kernel tree of that day:

| | raw `vmlinux32.wasm` | gzip -9 |
| --- | ---: | ---: |
| with ZFS | 11,491,119 | 3,763,098 |
| difference | about +2.9 MB | about +1.0 MB |

ZFS registers no new host imports. RAM at boot is not measured yet (the ARC
sizes itself from the guest's memory; `zfs_arc_max` is a module parameter,
settable on the command line as `zfs.zfs_arc_max=`).

## Checks

`KW_ZFS=1 kernel/build.sh kernel`, then the kernel row of testing.md
(kwtest: `ZFS: Loaded module v2.4.99-1` in the boot log; `park:` must pass,
every ZFS thread of a bare module parks), and a pool: boot Alpine with
`--disk FILE` (a sparse file), `apk add zfs`, `zpool create -f tank
/dev/wdb`, write, `zpool export tank`, `zpool import tank`, read; then `echo
1 > /proc/kwpark; sleep 5; cat /proc/kwpark` with the pool imported (`result
0`) and exported.
