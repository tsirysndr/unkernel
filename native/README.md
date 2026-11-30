<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# Native kernel host

The optional `unkernel` CLI runs single-CPU and SMP kernels with Wasmtime on
a 64-bit Unix host. Build it with Rust and Cargo. Preparing kernels also
requires Binaryen's `wasm-opt` on PATH. Node and JSPI are only needed by the
JavaScript host.

From the repository root, build once and boot any project root disk by giving
the kernel Wasm and the root filesystem image:

```sh
cargo build --release --locked
runner=target/release/unkernel

# Alpine Linux
"$runner" boot vendor/build/bundle/unkernel.wasm vendor/build/distro/alpine.erofs
# Debian Linux
"$runner" boot vendor/build/bundle/unkernel.wasm vendor/build/distro/debian.erofs
# FreeBSD
"$runner" boot vendor/build/freebsd/freebsd32.wasm vendor/build/freebsd/freebsd.img
# NetBSD
"$runner" boot vendor/build/netbsd/netbsd32.wasm vendor/build/netbsd/netbsd.img
# OpenBSD
"$runner" boot vendor/build/openbsd/openbsd32.wasm vendor/build/openbsd/openbsd.img
# XNU (Darwin)
"$runner" boot vendor/build/xnu/obj/RELEASE_ARM64_WASM/kernel.wasm vendor/build/xnu/root-apfs.img
```

`boot` recognizes the kernel, prepares and caches raw Wasm on first use,
and selects the root arguments and RAM size. The default is one vCPU.
Use `--cpus 2` for SMP, `--mem 1024` for 1024 MiB of RAM and `--jit`
for guest AArch64 compilation. With the standard project paths, the runner
finds the sibling SMP build. Otherwise supply the SMP kernel directly.
Linux uses the embedded initramfs or the project's `initramfs/base.cpio`
and mounts a `kwroot` distro image read-only. A standalone Linux root filesystem
boots directly from `/dev/wda` read-write. BSD and XNU attach writable root
disks. For XNU APFS, keep the volume UUID file (`IMAGE.uuid`) and
`kexts.kwkc` beside the root image.

Pass `--data FILE` to keep Alpine or Debian changes across boots. On first
use, the runner creates a sparse image from `--data-template FILE`, the
kernel’s bundled template, or `vendor/build/disk/kwdata.kwsparse.gz`, in
that order. Later boots reuse the file. Add `--snapshot` to discard that
session’s writes on exit.

Networking starts inside the Rust process by default (`--net user`). Guests
get IPv4 over Ethernet, DHCP (`10.0.2.15/24`), a gateway at `10.0.2.2`,
and DNS forwarding at `10.0.2.3`. TCP and UDP to the gateway reach host
loopback. External ping uses the host’s unprivileged ICMP datagram socket
where permitted. Use `--net-mtu N` to set the user network MTU (576–1500).

| Option | What it uses |
| --- | --- |
| `--net user` | In-process Rust networking |
| `--net-wisp URL` | A Wisp v1 relay at a `ws://` or `wss://` URL. The Rust client multiplexes guest TCP and UDP flows over one WebSocket. Repeat the flag to race relays. The first valid Wisp handshake wins, and new flows race again after a disconnect. Guest DNS returns synthetic IPv4 addresses and the relay resolves names. UDP requires relay support. |
| `--tailscale` | An in-process Rust Tailscale client. The guest keeps its DHCP address and the host maps it to the node’s tailnet IPv4 address. |
| `--net gvproxy` or `--net qemu` | A managed `gvproxy` or `qemu-system-aarch64` executable on PATH |
| `--net none` | Offline boot |

With user or Wisp networking, add `--forward 8080:80` to reach a guest TCP
service at `127.0.0.1:8080` on the host. The guest service must listen on
`10.0.2.15:80` or `0.0.0.0:80`. Repeat the flag for additional ports.
With `--net none`, the same flag forwards over vsock to `127.0.0.1:80` inside
the guest. Linux uses kwtty. FreeBSD, NetBSD, OpenBSD and XNU use kwforward,
which their multi-user image builds install and start at boot. Older disks
need the guest helper and its startup entry to use this mode.

Use `--mount ./src:/mnt/src` to share a host directory with a Linux guest
that includes kwvsock, 9P2000.L and kwbox. The rebuilt FreeBSD kernels also
accept the same option and mount each export with their in-kernel p9fs client. Append `:ro` for a read-only
export. Repeat the flag for multiple directories. The guest mounts the
exports over vsock even with Ethernet disabled. Writable exports modify the
host directory directly, including when the guest uses `--snapshot`.
On Linux, FreeBSD, NetBSD, OpenBSD and XNU, `--vsock-forward 8080:70000` connects host TCP
`127.0.0.1:8080` to a guest `AF_VSOCK` stream listener on port 70000.
This works with `--net none`. On the BSD ports, guest programs include
`<sys/vsock.h>` from the port. The image build installs this header.
FreeBSD, NetBSD and OpenBSD use Ethernet for `--forward` to guest TCP services.
NetBSD's stock `mount_9p` can mount a TCP server that speaks 9P2000.
For a server listening on host loopback port 5640, boot with `--net user`
and run `mkdir -p /mnt/share && mount_9p -4 -p 5640 10.0.2.2:/ /mnt/share`
in the guest. New NetBSD disks include `/dev/puffs`. On an older disk,
run `(cd /dev && sh MAKEDEV putter)` once as root.
With the rebuilt NetBSD kernel and a disk containing `/etc/rc.d/kw9p` and
`/dev/puffs`, `--mount HOSTDIR:/mnt/share[:ro]` starts the stock
`mount_9p` client at boot over vsock. It works with `--net none` and
requires no external 9P server. The NetBSD image build installs the boot
script. For an existing disk, copy `guest/netbsd/kw9p` to `/etc/rc.d/kw9p`
with mode 755 and create the PUFFS device as above.
OpenBSD's wasm kernel supports FUSE. On an image containing `/dev/fuse0`
and the `/sbin/mount_kw9p` boot helper, the same `--mount` option mounts
each export over vsock using 9P2000.L. The OpenBSD image build installs
the helper and starts it from `/etc/rc.local`.
XNU uses Darwin's native `AF_VSOCK` API. Its wasm kernel mounts each
`--mount HOSTDIR:/Volumes/share[:ro]` export with its built-in 9P2000.L
client. Existing APFS images work with the rebuilt kernel. Regular file
reads, writes and private mappings are supported. Shared writable mappings
are unsupported.
Use `--no-vsock` to boot Linux, FreeBSD, NetBSD, OpenBSD or XNU with the device disabled.

With `--tailscale`, use the login URL or set `TS_AUTHKEY`. Pass
`--tailscale-state FILE` to reuse a node identity, `--tailscale-login-server URL`
for Headscale, `--tailscale-accept-routes` for peer subnet routes, or
`--tailscale-exit-node NAME` for an exit node. `--net-wisp` can also carry
non-tailnet traffic in this mode. To explicitly run the older Node 24 SDK
helper, set `UNKERNEL_TAILNET_HELPER=/path/to/unkernel/js/node/tailnet-bridge.ts`.

Wasmtime compiles the kernel before starting the network helper and caches
the native code for later boots. Kernel loading reports progress only if it takes
ten seconds. To do the first compilation ahead of time, run
`"$runner" precompile vendor/build/freebsd/freebsd32.wasm` on the boot host.
Pass the SMP kernel to precompile when using multiple CPUs.
Each gvproxy or QEMU session owns its backend and private socket directory. A supervisor
reaps that backend and removes the directory when the runner exits, including
after a crash or SIGKILL.

For custom kernels or disk layouts, `prepare INPUT -o OUTPUT` and
`run OUTPUT` expose the initrd, kernel command line and individual disks
through `--initrd FILE`, `--append 'ARGS'` and repeatable `--disk PATH[:ro]`.
`run` accepts the same managed backends and defaults to offline.

## Architecture

The Cargo workspace builds one executable, `unkernel`. The CLI resolves boot
presets and owns the session lifetime. Its libraries are shared by all guest
ports.

| Crate | Responsibility |
| --- | --- |
| `unkernel-runtime` | Wasmtime instances, SMP, scheduler, guest JIT and host imports |
| `unkernel-kernel` | Prepare kernel Wasm with Binaryen and export the scheduler’s unwind memory |
| `unkernel-disk` | Raw image I/O and the in-memory write overlay for `--snapshot` |
| `unkernel-net` | User-mode networking, Wisp, native Tailscale, managed backends and Ethernet framing |
| `unkernel-vsock` | Guest vsock streams, kwtty loopback forwarding and host-directory exports over 9P2000.L |
| `unkernel-console` | Host terminal mode, dimensions and scripted input |

```mermaid
flowchart TD
    K["Kernel Wasm"] --> P["Binaryen Asyncify and exception conversion"]
    P --> W["Wasmtime instance per vCPU on its own host thread"]
    W <--> R["Guest RAM shared across vCPUs"]
    W -->|"kwemu emits a hot AArch64 region"| J["Wasmtime guest JIT (optional)"]
    J -->|"Install compiled function in this CPU’s table"| W
    W <-->|"wasm_switch_to and ret_from_fork"| S["Rust scheduler"]
    S --> A["Separate unwind memory and saved task stacks"]
    W <-->|"WASI preview 1 and unkernel imports"| D["Console, clocks, initrd, disk and Ethernet"]
    D <-->|"Input events and idle deadlines"| T["Tokio runtime"]
```

The guest scheduler chooses the next task. A switch unwinds the current
Wasm call into a second linear memory private to that CPU. The host saves those bytes with the
task's entry point and arguments. It calls `ret_from_fork` for a fresh
task or rewinds the saved invocation for a previously parked task. All
tasks see the same guest RAM. Only the live frames move on a switch.

Wasmtime executes on a blocking thread. Console and network readers feed
a bounded channel. On a single CPU, WASI `poll_oneoff` waits for input or a
clock deadline on Tokio. On SMP it waits on the primary CPU’s shared IRQ word.
Both host input and guest interprocessor interrupts notify that word. Raw disks use
synchronous positional I/O through the kwblk protocol. The Ethernet option
`--net-socket PATH` connects to a Unix stream carrying QEMU frames (a
four-byte big-endian length followed by the Ethernet payload). This option connects to an externally managed backend.

## Multiple CPUs

Prepare the SMP build of the selected kernel and pass the desired CPU count
to `run`. For example, from the repository root:

```sh
"$runner" prepare vendor/build/netbsd/netbsd-mp32.wasm -o vendor/build/native/netbsd-mp.wasm
"$runner" run vendor/build/native/netbsd-mp.wasm --cpus 2 --disk vendor/build/netbsd/netbsd.img --append root=ld0a
```

Linux uses `vendor/build/kernel-smp/vmlinux32.wasm` and an explicit
`--initrd vendor/build/initramfs/base.cpio` with `--append console=hvc0`.
FreeBSD and OpenBSD use their `*-mp32.wasm` artifacts. XNU uses
`vendor/build/xnu/obj-smp/RELEASE_ARM64_WASM/kernel.wasm`. Each port
caps the number of CPUs it brings online.

The kernel starts each secondary through `wasm_cpu_start`. All instances
reuse the compiled module. CPU 0 verifies the linker's shared-memory
initialization flag before starting a secondary at `kw_secondary_entry`.
Device state belongs to CPU 0. Secondary CPUs share the monotonic clock
origin and have their own globals, tables, and parked tasks.

Pass `--jit` to `run` to enable kwemu's guest AArch64 JIT on each CPU.
Wasmtime compiles hot regions emitted by kwemu and installs them in that
CPU's kernel function table. Omitting the flag or passing `--no-jit`
uses the interpreter. Each CPU reuses identical compiled regions. Because
Wasmtime retains instances for the lifetime of the store, each CPU admits up
to 4096 distinct regions or 16 MiB of module input. Once either limit is
reached, uncached regions use the interpreter.

Add `--stats` to `boot` or `run` for per-CPU guest JIT counters on stderr.
`installed` counts successful table installations, including `reused` cache
hits. `live` and `peak_live` count occupied guest slots. `install_ms` covers
all installation attempts, including compilation, cache hits and failures.

With the instrumented Linux bundle from `kernel/build.sh stats`, pass
`--jit --stats` to also see retired instructions, compiled instructions and
their share, handbacks and JIT exit reasons. The runtime reads the guest
counters when a CPU exits after installing a JIT region. A host timeout or
signal can end the session before that sample is available.

Run
`cargo test --release --locked` with Binaryen installed for the scheduler regression
test.
