# kernel/

Linux 7.3 built as one wasm module (`arch/wasm`, grown from Joel Severin's
linux-wasm port), with the kwemu aarch64 CPU (`src/`, contract in
`include/kw_emu.h`) linked in to run unmodified aarch64 user space, and the
bundle that carries it with the base initramfs (the guest side is in the
top-level `guest/`, its README.md). The overview is the top-level README.md; the
reference for changing anything here is in `.agents/` (start at
[.agents/kernel.md](../.agents/kernel.md)).

| Path | What |
| --- | --- |
| `build.sh` | every kernel-side build step (below) |
| `patches/linux/` | the kernel series on Linux v7.3.8 (`5c986616994`), applied as branch `kw-arm64-user` in `vendor/src/linux-wasm-kernel` (.agents/kernel.md, Tree and patch workflow) |
| `patches/llvm/` | the wasm-ld patches (.agents/toolchain.md) |
| `patches/zfs/` | the OpenZFS series, for a kernel with ZFS built in (`KW_ZFS=1`; .agents/kernel/zfs.md) |
| `tools/` | `bundle.mjs` (the bundle), `kwdiff.mjs` (the UP-to-SMP patch), `kwsparse.mjs`, `fake-llvm/` (Kbuild's toolchain wrapper), `env.sh` (host tools and the build helpers) |

## Build

`./setup.sh` (repository root) checks the prerequisites and runs `zig
build` and `kernel/build.sh all`. Steps, each on its own:

| Step | Output |
| --- | --- |
| `toolchain` | `wasm-ld` from LLVM 22.1.8 with `patches/llvm/` (clang 22 comes from the system; .agents/toolchain.md) |
| `binaryen` | Binaryen 134.a in `vendor/toolchain/binaryen` (`lower` fetches it if needed) |
| `kernel` | the UP kernel `vendor/build/kernel/vmlinux` (wasm64) with kwemu from `zig-out/lib/libkwemu.a`, then `lower` and the bundle; the quick loop |
| `smp` | the SMP kernel in `vendor/build/kernel-smp`, then the bundle with its patch |
| `lower` | `vmlinux32.wasm`, the 32-bit-memory build every host runs |
| `datadisk` | `vendor/build/disk/kwdata.kwsparse.gz`, the data disk template |
| `base` | the base initramfs `vendor/build/initramfs/base.cpio` and `base-test.cpio` (`guest/build.sh base`) and the bundle `vendor/build/bundle/unkernel.wasm` (kernel, base initramfs, command line, template, SMP patch), also copied to `web/kernel/`; `KW_BASE_OUT=dir` writes all three to dir and copies nothing |
| `distro [NAME...]` | the distro images `vendor/build/distro/NAME.{erofs,ext4}`, their ids `NAME.id` and the index `distros.json` (`guest/build.sh distro`) |
| `all` | all of the above |
| `stats` | `vendor/build/bundle/unkernel-stats.wasm`, kwemu with exit counters (`--stats`; not in `all`) |
| `patches`, `zfs-patches` | export the kernel tree's branch, or the OpenZFS tree's, as its patch series |

On macOS every step runs in a Linux container (`kernel/tools/Dockerfile`,
`kernel/tools/docker-build.sh`; .agents/toolchain.md, macOS host), and
`kernel/build.sh shell` opens a shell in it, with the kernel tree.

`kernel`, `smp`, `lower` and `datadisk` refresh the bundle when
`base.cpio` exists, and `distros.json` (its ABI and base id) when there are
images. `KSRC`, `KOUT`, `KOUT_SMP` and `KW_BUILD` build another tree or into
another output root; the header of `build.sh` lists every variable.
Downloads are pinned (`build.sh`, `tools/env.sh`, `guest/**/pins.sh`).

## Debian on wasm64 Zircon

From the repository root, run `kernel/zircon.sh debian` in a terminal.
Pass the CPU count as a second argument, for example `kernel/zircon.sh debian 2`.
The wasm64 SMP build supports up to four CPUs and uses the same Debian image.
The command builds missing artifacts and refreshes older kernels and images when
the Zircon patch or Debian image inputs change. It opens a Bash console as `debian` with
passwordless sudo. Neofetch runs at interactive login. Use `exit` to return
to the login prompt and Ctrl-] to stop the VM. The second account,
`operator`, authenticates for login and sudo with its password in
`vendor/build/zircon/login-passwords`. Guest writes last until the VM stops.

`kernel/zircon.sh debian-zbi` rebuilds the compressed image. The builder
uses Debian's arm64 dpkg in a temporary Linux wasm instance to preinstall
sudo, iputils-ping, iproute2, net-tools, procps, btop, Atuin and zoxide.
Interactive Bash uses Readline on the Zircon serial console. Each account has a writable home
for the lifetime of the VM. Start a personal Rex server with `rex server start`
and check it with `rex ls`. Use `ip link` to list interfaces.
The console’s `ifconfig` uses iproute2 to display addresses through rtnetlink
and delegates configuration requests to Debian net-tools. The Fuchsia network
stack configures eth0 by DHCP on the host’s user-mode network. The gateway is
`10.0.2.2` and Debian sends DNS queries to `10.0.2.3`. The build uses the
local Linux bundle, or a pinned published
bundle when building from a fresh checkout. Starnix runs the resulting image
on wasm64 Zircon. Debian BusyBox supplies the serial login. The console
reports the unavailable F25 netlink audit protocol to libaudit. Verify login,
sudo, Neofetch, loopback and gateway ping with `expect kernel/zircon/debian/test-console.exp`.

Apply the outbound AF_VSOCK source patch to a pinned F25 checkout with
`kernel/zircon.sh starnix-patch [checkout]`. It connects Linux stream
sockets through the Fuchsia vsock connector. The Debian boot image uses
prebuilt Workbench components. Activating the change requires rebuilding
the Starnix kernel and runner and routing the outbound connector. Inbound Rex
connections use the stock container controller and the board’s private vsock transport.

## Run

```sh
node js/cli.ts                                                    # Alpine on the bundle; Ctrl-] quits; --help lists options
node js/cli.ts --distro debian                                    # Debian; --distro none: the base shell
node js/cli.ts --append "console=hvc0 rdinit=/usr/bin/kwtest"     # kernel tests as /init (no distro)
node js/cli.ts --cpus 2 --append "console=hvc0 rdinit=/usr/bin/kwtest"   # the same on the SMP kernel
node js/cli.ts --kernel vendor/build/kernel/vmlinux --append "console=hvc0 rdinit=/usr/bin/kwtest"   # the wasm64 build (with base.cpio)
node js/cli.ts --data /tmp/kwdata.img                             # with the data disk at /data (changes persist)
```

Which tests to run for a change: .agents/testing.md.
