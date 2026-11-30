<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# Native kernel host

The optional `unkernel-native` CLI runs single-CPU and SMP kernels with Wasmtime on
a 64-bit Unix host. Build it with Rust and Cargo. Preparing kernels also
requires Binaryen's `wasm-opt` on PATH. Node and JSPI are only needed by the
JavaScript host.

```sh
cargo build --release --locked
runner=target/release/unkernel-native
mkdir -p vendor/build/native
"$runner" prepare vendor/build/bundle/unkernel.wasm -o vendor/build/native/linux.wasm
"$runner" run vendor/build/native/linux.wasm
```

Preparation instruments the module once and preserves its bundled initramfs
and command line. Use `--initrd FILE` and `--append 'ARGS'` to override them.
The console uses stdin and stdout. Ctrl-] quits an interactive session.

Each kernel uses the same two commands. For example, to boot NetBSD after
building its kernel and disk with `kernel/netbsd.sh`,

```sh
"$runner" prepare vendor/build/netbsd/netbsd32.wasm -o vendor/build/native/netbsd.wasm
"$runner" run vendor/build/native/netbsd.wasm --disk vendor/build/netbsd/netbsd.img --append root=ld0a
```

`--disk PATH` attaches a writable raw image and persists guest writes.
Append `:ro` for a read-only attachment. Supply multiple disks in guest
device order. FreeBSD uses `freebsd32.wasm`, its raw disk, `--mem 1024`
and `--append 'vfs.root.mountfrom=ufs:/dev/kwblk0'`. OpenBSD uses
`openbsd32.wasm` and its raw disk. XNU's APFS configuration uses its
wasm64 kernel, `--mem 2048`, the APFS image followed by `kexts.kwkc:ro`,
and the same `fips_mode=64 rd=uuid boot-uuid=UUID` arguments as
`ROOT=apfs kernel/xnu.sh boot`.

## Architecture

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
four-byte big-endian length followed by the Ethernet payload). The user
supplies the network backend and its subnet.

For a backend with the gateway and DNS server expected by the XNU image,
run this in a separate terminal. QEMU supplies only the Ethernet backend.

```sh
qemu-system-aarch64 -machine none -nodefaults -display none -monitor none -serial none \
  -netdev user,id=outside \
  -netdev stream,id=inside,server=on,addr.type=unix,addr.path="$PWD/vendor/build/native/net.sock" \
  -netdev hubport,id=wan,hubid=0,netdev=outside \
  -netdev hubport,id=lan,hubid=0,netdev=inside
```

Pass `--net-socket "$PWD/vendor/build/native/net.sock"` to `run`.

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

Run
`cargo test --locked` with Binaryen installed for the scheduler regression
test.
