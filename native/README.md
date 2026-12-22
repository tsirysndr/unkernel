<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# Native kernel host

The optional `unkernel` CLI runs single-CPU and SMP kernels with Wasmtime on
a 64-bit Unix host. Build it with Rust and Cargo. Preparing kernels also
requires Binaryen's `wasm-opt` on PATH. Node and JSPI are only needed by the
JavaScript host.

From the repository root, build once. Running `unkernel` alone boots Alpine.
Use `boot --distro nixos` or `boot --distro debian`, `boot --distro none` for the base shell, or
`boot --os freebsd|netbsd|openbsd|zircon|xnu` for another local build. Linux accepts
`--user NAME` for the console. You can also supply the exact kernel and disk:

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
# Zircon with the Starnix Debian console
"$runner" --os zircon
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

By default, `boot` and `run` open local disk images read-only on the host.
Guest writes go into a private memory overlay and disappear when the run exits.
Use `--persist-disks` to write changes back to writable local images or remote disk exports. Disks
attached with `:ro` stay read-only in the guest. The existing `--snapshot`
flag explicitly selects the default ephemeral mode.

Pass `--data FILE` to attach a Linux data disk. If it is missing,
the runner seeds it from `--data-template FILE`, the kernel’s bundled template,
or `vendor/build/disk/kwdata.kwsparse.gz`, in that order. By default the new
disk is temporary. With `--persist-disks`, the runner creates the named file
and reuses it across boots.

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
With Ethernet enabled, `--forward-loopback 8080:80` explicitly targets the
guest loopback over vsock on all five ports. It can coexist with Ethernet
`--forward` listeners on other host ports.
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
For worker upgrades, run
`native/scripts/install-worker-kernel "$runner" STAGED_KERNEL ACTIVE_KERNEL`
from the service working directory with its user and cache environment. The
installer precompiles the staged bytes before replacing the active kernel.
Install each changed UP and SMP variant on each worker before restarting guests.
Each gvproxy or QEMU session owns its backend and private socket directory. A supervisor
reaps that backend and removes the directory when the runner exits, including
after a crash or SIGKILL.

For custom kernels or disk layouts, `prepare INPUT -o OUTPUT` and
`run OUTPUT` expose the initrd, kernel command line and individual disks
through `--initrd FILE`, `--append 'ARGS'` and repeatable `--disk PATH[:ro]`.
`run` accepts the same managed backends and defaults to user networking.

## Guest sessions

Pass `--control SOCKET` to serve the guest's kwtty protocol on a Unix socket.
Its parent directory must belong to you and have mode 0700. Other processes
with access to that socket can run commands as a guest user, including root.
The Linux image needs kwtty. Start the runner in one terminal:

```sh
control_dir=$(mktemp -d)
echo "$control_dir/vm.sock"
target/release/unkernel boot --control "$control_dir/vm.sock"
```

In another terminal, set `sock` to the printed path:

```sh
target/release/unkernel exec --socket "$sock" -- id
printf 'hello\n' | target/release/unkernel exec --socket "$sock" -- wc -c
target/release/unkernel exec --socket "$sock" -t -- sh
target/release/unkernel fetch --socket "$sock" http://localhost:8080/
```

Piped commands preserve stdin, stdout, stderr and exit status. Use `--cwd`
or `--user` to select the guest working directory or account. A PTY with
`--session NAME` accepts takeover using `exec --socket "$sock" --attach NAME`
while the original client is live. The Rust library `unkernel-client`
exposes `exec`, a byte-stream `connect`, and streaming HTTP/1.1 `fetch`.
Loopback connections also work with BSD and XNU images containing kwforward.

## Guest devices and profiling

Linux guests with the respective drivers accept these options:

| Option | Guest or host interface |
| --- | --- |
| `--display[=WIDTHxHEIGHT]` | Headless XRGB8888 framebuffer and evdev keyboard, mouse and tablet. Scripted input accepts `{key=KeyA}`, `{rel=2,-3}`, `{btn=left:1}`, `{abs=50%,50%}`, wheel events, and `{fb=FILE}` to save an open framebuffer as a new PPM file. |
| `--sound`, `--sound-wav FILE` | PCM playback sink, optionally recorded in a new stereo 48 kHz, 16-bit WAV. |
| `--sound-in`, `--sound-in-wav FILE` | A 440 Hz capture tone or an 8-bit or 16-bit PCM WAV, mixed to mono and resampled for the guest. |
| `--camera` | V4L2 moving test pattern in I420, NV12 or YUYV format. |
| `--serial` | Four guest serial ports, with loopback attached to `/dev/ttyACM0`. |
| `--profile FILE` | Write a new JSON histogram on guest shutdown. Each row identifies CPU, process, PC, previous block, file and offset, sample kind, execution tier and count. `--profile-insns N` selects the instruction interval. `--profile-hz N` selects time samples per second on shared-memory kernels. Supply a matching unpacked guest filesystem with `--profile-root DIR` to resolve ELF symbols. |

## Boot assets

Kernel and initrd HTTP(S) URLs download to the local cache. An HTTP(S) root
disk or `run --disk URL` reads blocks on demand with HTTP Range and keeps
writes in a session overlay. A server must return valid partial content.
Named distros use the checkout's built images or download and verify the
release image against its `distros.json`. Named BSD disks downloaded from
a release are unpacked once and retain writes. `UNKERNEL_CACHE_DIR` selects
the cache and `UNKERNEL_RELEASE_URL` selects the release directory.
XNU requires a local macOS root disk and its sidecars.

Use `ukdisk://HOST:PORT` for a native remote block device. The Tokio provider serves a raw image, an S3 or R2 volume, a PostgreSQL volume or a custom backend, and also supports authenticated WebTransport through Quinn. [Attach examples and protocol](crates/remote-disk/ARCHITECTURE.md) · [Benchmarks](crates/remote-disk/BENCHMARKS.md).

## Live checkpoints

For an interpreter guest, start with `boot --save FILE`.
Send SIGUSR1 to the runner, or include `{save}` in scripted input. At the
next safe point the runner writes a new compressed checkpoint and
continues execution. Each run writes its destination once. Resume with `boot --restore FILE` and the same kernel,
initrd, disk contents, command line and RAM size. Disk writes use private
overlays during both runs. Each restore begins from the saved CPU state,
parked task stacks, memory and dirty disk pages. This mode supports a
console, local block disks and optional user networking. On managed Linux
guests, open shell tabs stay connected to the parent and the child accepts
fresh PTYs. Other vsock services, external network backends, port forwards,
media devices and guest JIT require further checkpoint support.

Linux SMP kernels with the guest park/resume protocol support multi-core
checkpoints. For example, run `unkernel boot --branchable --cpus 2` and
restore with the same CPU count. Linux parks runnable tasks and brings
online CPUs to a consistent point before the host captures shared RAM and
disk overlays. On restore Linux restarts the secondary CPUs and resumes
the parked tasks. For FreeBSD, NetBSD, OpenBSD and XNU SMP guests, `boot`
prepares checkpoint safe points in the kernel module. The host freezes all
started vCPUs, saves their private stacks and globals with shared RAM and
disk overlays, then releases the parent. Restore uses the same vCPU count.
For an explicit `run`, prepare the original BSD or XNU SMP module with
`unkernel prepare --smp-checkpoint KERNEL -o PREPARED`.

### Branch a running machine

Enable **Live branching** in the machine creation form or add
`"branchable": true` to the definition’s `options`. This selects interpreter
checkpoint mode. Each branch gets its own IPv4 network with DHCP and DNS
by default. Use `--net=none` for an offline machine. Restoring a checkpoint
automatically uses its saved network mode. The parent keeps its connections. The
child starts with fresh NAT and packet queues and resets inherited TCP sessions.
Once the guest is running, choose **Branch machine**.
The parent continues after capture. The new machine starts in the
`created` state. Select **Start** to resume its saved RAM, scheduler and disk
overlays. Each subsequent start of the child resumes that same branch point.
You can branch a child immediately, before its first start. The new branch
shares the saved checkpoint and gets its own disk overlay when started. Branching
a running child captures its current state. Each branch owns its checkpoint, so deleting
its parent is safe. Keep the kernel, initrd and backing images available.

In the SSH dashboard, a live branch gets a private persistent disk and its own
`branch-…` SSH username. Use the command shown on its row with the same SSH
key. Rex accepts the same address with an `ssh://` prefix on supported guests.
The first start resumes the captured RAM. Later starts boot from the branch’s
disk. Deleting the branch permanently removes that disk and its saved checkpoint.

From the CLI, set `UNKERNEL_API_TOKEN` and run `unkernel branch MACHINE`.
It prints the new machine status, including its ID and `parent_id`.
Use `--api URL` for a different server. For standalone guests:

```sh
unkernel boot --branchable --distro none
# In another terminal, use the socket path printed by the parent.
unkernel branch --socket "$socket" --output child.kw
unkernel boot --branchable --distro none --restore child.kw
```

Use the same kernel, disk and memory arguments when restoring. Each capture
requires a new output filename.

For managed machines, set `UNKERNEL_API_TOKEN` to the token printed by
`unkernel serve`. Each command accepts `--api URL` for a different server.

```sh
unkernel list                 # ls is an alias
unkernel ps                   # running machines
unkernel start MACHINE        # machine name or ID
unkernel shell MACHINE        # sh is an alias; Ctrl+] detaches
unkernel stop MACHINE
```

## SSH guest access

Start the API and the SSH gateway in separate terminals. Give both processes
the same `UNKERNEL_API_TOKEN`. The SSH client only needs its own SSH key.

```sh
target/release/unkernel serve
target/release/unkernel ssh-server
ssh -p 2222 localhost
```

To start from the [example gateway configuration](examples/ssh-gateway.toml), run
`target/release/unkernel ssh-server --config native/examples/ssh-gateway.toml`.
TOML keys match the long flag names without the leading `--`. Explicit flags
override the file, and omitted settings use the gateway defaults. For example,
`--network=false` overrides `network = true`. Relative host key and database
paths in TOML resolve from the configuration file's directory. The machine
API resolves `data-template` on its own host.

The gateway listens on loopback by default. Use `--listen 0.0.0.0:2222` to
accept remote clients. Use `--api URL` to reach an API on another host. The
gateway generates an Ed25519 host key under `$XDG_STATE_HOME/unkernel` or
`~/.local/state/unkernel`. Supply `--host-key FILE` to choose its location.

For a same-host deployment with Caddy, the [example Caddyfile](examples/caddy/Caddyfile)
uses `caddy-l4` to forward TCP port 2223 to the gateway on `127.0.0.1:2222`.
Clients connect with `ssh -p 2223 ssh.example.com` and authenticate directly with unkernel.

The first interactive shell request for a verified public key starts a private
Alpine Linux machine. All SSH usernames for that key reach the same machine.
Each connection opens a fresh guest PTY. An open shell keeps the machine active.
After 48 hours without access, the worker stops the machine. The next SSH
connection starts it again with the same private disk for that key and OS.
Linux mounts the shared distro image read-only and keeps changes on its data disk.
BSD and XNU boot a writable private copy of the shared root image. SQLite stores
key ownership and daily usage on the API host. The private disk lives beside
the machine database in its `.workers` directory.

| Gateway option | Default | Applies to new keys |
| --- | --- | --- |
| `--guest` | `alpine` | `alpine`, `debian`, `nixos`, `codex`, `claude`, `opencode`, `kiro`, `hermes`, `openclaw`, `freebsd`, `netbsd`, `openbsd`, or `xnu` |
| `--cpus` | 1 | Allocated vCPUs |
| `--memory-mib` | OS boot profile | 512 MiB for new guests, 1920 MiB for Zircon |
| `--daily-seconds` | 3600 | Running-time allowance per UTC day |
| `--data-template` | Project `kwdata.kwsparse.gz` | Linux private disk size, 4 GiB with the default template |
| `--network` | Off | Enable user-mode guest networking |

Provide guest assets on the API host. BSD and XNU get a private writable copy
of the selected port's root disk, with its original capacity. Their guest
login prompt appears over SSH. Linux attaches the distro read-only with a
separate writable data disk.

The API checks available CPUs, memory, disk space, and existing reservations
before provisioning or restarting an SSH guest. A full host returns
`resource limit reached` with the limiting resource. Reconnecting to a live
guest reuses its allocation. Running time includes boot and time spent
disconnected or paused. At the daily limit the API stops the guest. The next
UTC day brings a new allowance.

### Herdr mobile

Linux workerd sandboxes include `herdr-core` (`hc`). In the Herdr Android app,
add the gateway hostname with the Linux profile as the SSH username and use
the key for your sandbox. For Alpine, use `alpine@ssh.tsiry-sandratraina.com`.
The gateway sends the Herdr protocol to that sandbox, including when an explicit
connection wakes a stopped sandbox.

Linux images also include the Herdr TUI. Its daemon starts as the console user
at boot. Run `herdr` from an interactive SSH shell to attach to it.

To check the bridge from a terminal, send an API request over a noninteractive
SSH session.

```sh
printf '%s\n' '{"id":1,"method":"server.status","params":{}}' |
    ssh -T alpine@ssh.tsiry-sandratraina.com hc connect
```

### Gateway tracing and rate limits

The gateway emits structured events on stderr and records connection, authentication,
machine assignment, shell, and refusal events in SQLite. The default database is
`$XDG_STATE_HOME/unkernel/ssh-gateway.sqlite3` (falling back to `~/.local/state/unkernel`).
Use `--gateway-database FILE` to choose its location and `--log-level warn` to show
only warnings and errors on stderr. The gateway prunes events older than seven days hourly.

```sh
sqlite3 ~/.local/state/unkernel/ssh-gateway.sqlite3 \
  "SELECT datetime(timestamp,'unixepoch'), connection, event, reason FROM ssh_events ORDER BY id DESC LIMIT 20;"
```

Each gateway process shares a pool of 64 unauthenticated connections across its
SSH listeners. When the pool is full, it closes new sockets before querying the
rate-limit store or negotiating SSH. Authentication must finish within 30 seconds
of acceptance. An authenticated session releases its slot and can stay open.
Configure the pool with `--max-unauthenticated` and the deadline with
`--auth-timeout-seconds`, or the corresponding TOML keys.

Token buckets protect admission. `--connections-per-minute` defaults to 60
TCP connections per peer IP, checked before SSH negotiation. `--shells-per-minute`
gives each verified key 20 interactive logins per minute and a separate allowance of
20 control or forwarding connections per minute by default. The gateway checks these
limits before contacting the machine API. Rex control and terminal channels on one
authenticated SSH transport share one admission. Herdr has a separate allowance per
verified key and sandbox, so reconnects to one host leave the others accessible. Each bucket starts with a full minute of capacity and refills continuously.
Rate-limit state survives gateway restarts. Behind the example Caddy TCP proxy,
connections share Caddy's peer-IP bucket. The per-key limit still applies individually.

Run a worker with `unkernel serve --ssh-cpu-overcommit` to allow SSH guest starts and
relocations to share its CPUs once their reservations exceed the host CPU count.
The worker still enforces available memory and disk space.

First-machine admission defaults to 10 new keys per rolling hour and 100
registered keys in total. Configure `new-machines-per-hour` and
`max-registered-machines` on the coordinator (or standalone gateway).
Setting either limit to zero pauses first registrations. Existing placements
can reconnect and imported accounts count toward the total without consuming
the hourly budget.

The gateway reserves one placement and records its admission time in the same
SQLite write transaction before requesting a private disk from the worker.
A retry after a failed or interrupted boot uses that reservation. The total
counts durable placements, including stopped guests, and worker-side capacity
checks still apply to disk bytes, CPU and RAM.

For hostname-specific guests, assign each tunnel hostname a separate SSH origin
port. On the coordinator, `guest-listen = ["debian=127.0.0.1:2223",
"freebsd=127.0.0.1:2224"]` adds those profiles alongside the primary listener.
Each additional profile has its own per-key placement and disk. All profiles
share the coordinator's registration budget, worker pool and per-key shell
rate limit. Enroll external workers once with `unkernel join` and install the
profiles they should host under their machine API working directory.

With one public IP and SSH port, enable `guest-username = true` on the gateway
that manages the placement database. Clients can use `ssh debian@ssh.example.com`
or select `alpine`, `freebsd`, `openbsd`, `netbsd`, `zircon`, or `xnu` the same way.
Use `ssh -N -L 8080:localhost:3000 debian@ssh.example.com` to reach a service
listening on port 3000 of your Debian guest through port 8080 on your computer.
The gateway accepts `localhost` and `127.0.0.1` as guest destinations.

Zircon opens the machine’s Starnix Debian serial console. Its root lives in RAM
for the duration of the boot. Place `zircon.wasm` and `debian.zbi` under
`vendor/build/zircon` on the worker.
For Alpine, Debian, NixOS, FreeBSD, XNU and Zircon guests with Rex installed, use
`rex -S ssh://debian@ssh.example.com ls` with the guest’s SSH username. The gateway uses the
authenticated key’s guest for Rex server discovery and socket forwarding. If discovery takes
longer than three seconds, the gateway supplies a temporary terminal tab showing the guest’s
startup status. The same tab receives the guest’s initial terminal screen when Rex is ready.
Input typed while waiting is discarded.
Other usernames use the listener’s configured guest. Username and listener
selection reconnect the same key to the same guest for that OS.
To restrict an OS to a registered worker, set
`guest-worker = ["xnu=WORKER_ID"]` using its 32-character database identity. Repeat the OS with
additional worker identities to allow any of them to host new guests.

Use `unkernel join WORKER_URL --weight 2` on the coordinator to give a worker
twice the placement weight of a default worker. Among eligible workers the
coordinator minimizes assigned guests divided by weight. Rejoining without
`--weight` preserves the saved value.

### Multiple workers and SSH gateways

The [self-hosted workerd backend](examples/workerd/README.md) runs Alpine inside a Durable Object with a SQLite-backed disk.
The [Cloudflare container Workers](examples/cloudflare/README.md) serve Debian trixie, Gentoo, Fedora, Slackware
and NixOS containers on Cloudflare's `basic`, `standard-1` and `standard-2` instance types. The SSH username
selects the distribution and the instance type: `basic`, `standard-1` and `standard-2` for Debian, and
`gentoo-basic`, `fedora-1`, `nixos-2` and the like for the others. Each profile requires exactly one
`guest-worker` pin, and the containers join the owner's sandbox tailnet.

Each native worker runs `unkernel serve` with its own machine database, guest images
and disks. The SSH coordinator owns the gateway SQLite database. It stores
worker identities, API credentials, SSH key placements, events and rate limits.
Additional SSH gateways contact the coordinator over HTTP and connect directly
to the selected worker for terminal traffic. A TCP load balancer can distribute
SSH connections across the gateways.

A gateway-only host can build the standalone executable with
`cargo build --release -p unkernel-ssh --bin unkernel-gateway`. It supports
the same `ssh-server` and `join` commands as the full runner. Set `api` to
the primary worker's private machine API. Running `join` with that same
URL registers its identity and imports its existing placements using
`UNKERNEL_API_TOKEN`. Different addresses for the same guest profile
share the same per-key machine.

For example, use three hosts on an encrypted private network. Use addresses
reachable from **all gateways** for every machine API, including the primary.
Install the selected guest's boot assets at the expected paths on every worker.

1. On the primary host, start its API and coordinator in separate terminals.
   Set the same `UNKERNEL_API_TOKEN` for both, and set a distinct
   `UNKERNEL_CLUSTER_TOKEN` on every gateway. Generate a secret once with
   `openssl rand -hex 32` and distribute it privately.

   ```sh
   unkernel serve --listen 10.0.0.10:7781
   unkernel ssh-server --api http://10.0.0.10:7781 --listen 10.0.0.10:2222 --coordinator-listen 10.0.0.10:7782
   ```

2. On each additional compute host, set its own `UNKERNEL_API_TOKEN` and start
   its machine API. On the coordinator host, set `UNKERNEL_WORKER_TOKEN` to
   that worker's token and run `join`. The live gateway picks up the worker
   immediately. Repeat the join to update its address or credentials.

   ```sh
   # Compute host
   unkernel serve --listen 10.0.0.11:7781
   # Coordinator host, using the coordinator's primary API token
   unkernel join http://10.0.0.11:7781 --api http://10.0.0.10:7781
   ```

   When using TOML, pass the coordinator's `--config FILE` to both
   `ssh-server` and `join` so they use the same API and gateway database.

3. On an additional gateway, set `UNKERNEL_CLUSTER_TOKEN`. For gateways behind
   the same SSH hostname, provision the same owner-only SSH host key on each.

   ```sh
   unkernel ssh-server --listen 10.0.0.12:2222 --coordinator http://10.0.0.10:7782 --host-key /secure/ssh_host_ed25519_key
   ```

The coordinator checks worker capacity for each new key, then atomically records
a placement on an eligible worker with the fewest assigned keys. Enrolling a
worker imports existing SSH accounts. Reconnects through any gateway use the
recorded worker. If the owner of a stopped SSH guest is full, the coordinator
moves its private disk, machine identity and usage counters to another eligible
worker. A reconnect resumes an interrupted copy at its last verified block.
The old worker keeps its disk file and rejects stale start requests. Running
guests stay on their current worker. If that worker goes offline, its guest becomes available again
when the worker returns with its original machine database and disks.

SQLite has one authoritative host. Back up the gateway database using SQLite's
backup mechanism and protect the backup as a credential. A coordinator outage
blocks new admissions across gateways. Keep coordinator and worker API traffic
on an encrypted private network or behind HTTPS with trusted certificates.

### Coordinator dashboard

Enable the embedded cluster dashboard on the coordinator with
`--admin-listen 127.0.0.1:7783` (TOML `admin-listen`). Open
`http://127.0.0.1:7783/cluster` and enter the generated admin token printed
at startup. Set a distinct `UNKERNEL_ADMIN_TOKEN` for a stable credential.
For remote access, use an SSH tunnel or the HTTPS reverse proxy in
`native/examples/ssh-welcome/Caddyfile`, which serves the login page at `/admin`.
The Clients view groups guest states by SSH fingerprint and reports distinct clients,
current machines, and counts by OS. It updates over authenticated SSE and flags partial worker inventories. Filter by
fingerprint, OS or machine state. The activity chart shows up to 30 minutes of
connections, opened shells and refusals or failures in one-minute buckets.
To add a Cluster link to the machine dashboard, start the machine API with
`unkernel serve --cluster-dashboard https://admin.example.com/cluster`.

The overview shows registrations against the rolling hourly and total budgets.
Pause new registrations takes effect across gateways and survives coordinator
restarts. Existing keys can reconnect. Resume restores the configured budget
checks. Workers lists registered identities and assigned keys. While the dashboard is open, the coordinator queries workers for available
vCPUs, memory and disk space and streams the results to the dashboard. Placements and Logs
show up to 100 recent records and support SSH fingerprint prefix searches. In Logs, filter by event type or search the displayed text.

### Wisp relay

The gateway can also serve the browser page's guest network: a Wisp v1
server (TCP streams and UDP flows multiplexed over one WebSocket, the backend
of `wispBackend()` in the SDK) on its own listener with
`--wisp-listen 127.0.0.1:6680` (TOML `wisp-listen`). It answers only the
Origins listed in `--wisp-origins https://ssh.example.com` (TOML
`wisp-origins`, repeatable; at least one is required) and any other Origin,
or none, with 404. Every path upgrades, so an HTTPS reverse proxy can forward
`https://host/wisp/` to it unchanged. Destinations are resolved on the
gateway and limited to public addresses: loopback, private, link-local,
carrier NAT and benchmarking ranges are refused, also when embedded in an
IPv6 address, as is port 0. A connection may hold 512 streams; each TCP
stream has a credit of 128 packets, a stream idle for ten minutes (one
minute for UDP) is closed, and so is a connection without streams or
packets for ten minutes.

## Personal guest dashboard

Run `ssh ui@ssh.tsiry-sandratraina.com` and open the printed HTTPS link. Each link
can be redeemed once within ten minutes. The dashboard renews its eight-hour
session by signing a challenge with a non-exportable browser key. After 30 days
without renewal, or when switching browser profiles, open a new SSH link.
Select **SSH fingerprint** to see which SSH key owns the workspace.
The dashboard lists guests owned by the authenticated SSH key, streams state
changes over SSE, and opens an independent wterm terminal. Stop and restart
disconnect active sessions on the selected guest.

To enable this login, set `UNKERNEL_WORKSPACE_ORIGIN` to the public HTTPS origin
on the public gateway and the gateway serving `admin-listen`. Both services use
the same gateway database. The example Caddyfile serves the React bundle for
workspace links and proxies the workspace API to the loopback listener.

### Tab workers

A browser tab running the Debian unkernel can register itself as a worker.
`POST /v1/workspaces/try` (no authentication, one registration per minute per
IP, an initial burst of up to 30 registrations, and at most 20 live tabs)
returns a tab name such as `amber-otter-42`, an owner
key, a machine ID, a bearer token, a one-time ticket and the tunnel URL. The tab
opens the WebSocket `/v1/workspaces/try/{slot}/tunnel?ticket=…` within two
minutes and serves its machine API over it: the gateway multiplexes HTTP
requests and WebSockets onto that tunnel (`native/try/PROTOCOL.md`)
and binds a loopback port in 45000–49999 for the tab. `ssh amber-otter-42@…`
with any key, Rex, Herdr and `ssh -L` forwards then reach the tab's guest
through that port exactly as they reach a private worker; the SSH listener only
reads the `ssh_tabs` table, so it may run in a separate process sharing the
gateway database with the `admin-listen` service. When the tunnel closes the
tab has 60 s to reconnect before its name is freed and the port closed; the
reaper first asks the enrollment service (`UNKERNEL_ENROLL_URL`, default
`http://127.0.0.1:28449`) to `DELETE /v1/sandbox-enroll/{owner}/{instance}`
with the tab's token, which removes the tab's Headscale node. Every
registration also returns a restore `link`: posting `{"restore": "<link>"}`
later registers a new tab with the same name, owner key and machine ID (the
browser keeps the disk), `409` while that sandbox is still registered; the
gateway keeps only the link's hash in `ssh_tab_links` and drops links unused
for 90 days. The registration carries the Headscale control key (read once
from the loopback proxy of `native/examples/private-worker/Caddyfile`), and
the tab's token authorizes `POST /v1/sandbox-enroll/{owner}/{instance}` in
`native/examples/sandbox-tailnet/enroll-http.py` once the gateway sees the
tab's machine running.

## Embedded machine console

Run `target/release/unkernel serve` and open `http://127.0.0.1:7781/`.
Enter the server’s bearer token to manage machines and type into the guest
console in the bottom pane. The boot tab shows the machine's serial console. Use **+** to open an independent
guest shell with its own PTY and input stream. Linux uses kwtty. FreeBSD,
NetBSD, OpenBSD and XNU use kwforward to launch the guest login prompt.
Images built with the earlier forwarding-only kwforward need the updated
guest binary. FreeBSD, NetBSD, and OpenBSD images provide the console user
`unkernel`. Enter the username at the login prompt to open a passwordless
session. Run `sudo -i` for a passwordless root shell. Close a tab with its **×** button.
Shutting down a machine closes its tabs. Use the two layout buttons at the top right to
show or hide the sidebar and console. The sidebar lists machine definitions, and the
status line shows the current input mode. Press `?` for keyboard shortcuts.
The tab remembers a successful sign-in across reloads. Disconnect clears its
saved token, as does an authentication rejection from the server.

The Rust executable contains the frontend, wterm parser and dependencies.
To change the UI, use Bun in `native/ui`, then rebuild the executable:

```sh
(cd native/ui && bun install --frozen-lockfile && bun run build)
cargo build --release --locked -p unkernel
```

The React source groups feature components under `src/access`, `src/machines`
and `src/console`. The shell, sidebar, router and status line live in `src/app`.

Keep `native/ui/bundle` with source changes so a Cargo-only checkout builds the
same interface. The embedded dependency notices are available at `/ui/licenses`.

## Machine REST API

Start the Tokio/Axum server with the release binary. By default it binds to
`127.0.0.1:7781` and prints a new 256-bit bearer token once on stderr. Supply
`UNKERNEL_API_TOKEN` or `--token` for a stable token. The token grants the
same host file and guest access as the account running the CLI. Use a TLS
reverse proxy or an SSH tunnel for remote access.

```sh
target/release/unkernel serve
# Or use a stable token, a different port and an explicit database
UNKERNEL_API_TOKEN="$TOKEN" target/release/unkernel serve \
  --listen 127.0.0.1:8081 --database ~/.local/state/unkernel/lab.sqlite3
```

In another terminal, set `TOKEN` to the server's token. This example starts
Alpine with the default kernel and root disk. The ID comes from the create
response.

```sh
api=http://127.0.0.1:7781/v1/machines
auth="Authorization: Bearer $TOKEN"
id=$(curl -fsS -H "$auth" --json '{"command":"boot","args":["--net","none"]}' "$api" | jq -r .id)
curl -fsS -H "$auth" -X POST "$api/$id/start"
curl -fsS -H "$auth" "$api/$id/logs"
printf 'uname -a\n' | curl -fsS -H "$auth" --data-binary @- "$api/$id/stdin"
curl -fsS -H "$auth" -X POST "$api/$id/stop"
```

Each machine receives a stable 64-character hexadecimal ID and a generated name
such as `quiet_hopper`. The API returns the full ID. `unkernel ls` and
`unkernel ps` display its first 12 characters. Machine commands and API routes
accept the displayed ID, the full ID, or the name.

A definition takes `command` (default `boot`), `args` (an ordered array,
default empty), and an optional host working directory `cwd`. Pass each CLI
argument as a JSON string. For example, FreeBSD with two CPUs takes
`{"options":{"os":"freebsd","cpus":2}}`. In `options`, use long CLI names,
`true` for switches, and arrays for repeated options. The saved configuration
expands these into arguments before the explicit `args` list. A prepared kernel can use
`{"command":"run","args":["kernel.wasm","--disk","root.img","--mem","512"]}`.
The server uses the CLI's argument parser and stores the resolved working
directory so relative paths remain valid across server restarts. `prepare`,
`precompile`, `exec`, and `fetch` can also run as managed processes. For
`exec` and `fetch`, supply the guest's existing `--socket` as on the CLI.

| Request | Result |
| --- | --- |
| `POST /v1/machines` | Create a definition and return its ID (201). An empty JSON object selects the boot defaults. |
| `GET /v1/machines`, `GET /v1/machines/{id}` | List machines or inspect lifecycle state and last exit code. |
| `GET /v1/machines/{id}/config` | Read the saved arguments and working directory. |
| `PUT /v1/machines/{id}`, `DELETE /v1/machines/{id}` | Replace or remove an inactive definition. Guest disk and checkpoint files are retained. |
| `POST /v1/machines/{id}/branch` | Capture the running guest at its next scheduler safe point, or branch a newly created child from its saved checkpoint. Returns 201 with the child status and parent ID once the checkpoint and definition are saved. An empty body is required. Check `can_branch` in machine status for readiness. |
| `POST /v1/machines/{id}/start` | Launch the saved command. Running means the host process has been launched. Guest readiness appears in its logs. |
| `POST /v1/machines/{id}/pause`, `resume` | Suspend or continue the guest process group. |
| `POST /v1/machines/{id}/stop`, `restart` | Terminate the current run. Restart launches a fresh run of the saved definition after the old one exits. Poll status for completion. For an orderly guest filesystem shutdown, send its power-off command through stdin. |
| `POST /v1/machines/{id}/checkpoint` | Request capture at the next safe context switch for a guest launched with `--save FILE`. Wait for the completion message in the logs. A definition using `--restore FILE` resumes it. |
| `POST /v1/machines/{id}/stdin`, `eof` | Queue raw stdin bytes (up to 64 KiB per request) or close stdin. |
| `GET /v1/machines/{id}/logs` | Read the latest 256 KiB of combined output for the current or last run. The console follows boot output immediately on start or restart. To follow over HTTP, pass `follow=true`, the last `x-log-run` as `run`, and the next byte `offset`. A caught-up request waits up to 20 seconds for new output. Logs live in memory and reset at the next launch. |

Every endpoint requires `Authorization: Bearer TOKEN`. Conflicting lifecycle
operations return 409. SQLite stores the definitions (including any secret
arguments), state and exit codes in an owner-only file at
`$XDG_STATE_HOME/unkernel/machines.sqlite3`, defaulting to
`~/.local/state/unkernel/machines.sqlite3`. One server owns a database at a
time. A clean shutdown stops its guests. If the server dies, workers stop
their guests when the control connection closes, and the next server reports
previously active definitions as `interrupted`.

## Architecture

For deployment topology, see the [sandbox cluster architecture diagram](examples/workerd/ARCHITECTURE.md).

The Cargo workspace builds one executable, `unkernel`. The CLI resolves boot
presets and owns the session lifetime. Its libraries are shared by all guest
ports.

| Crate | Responsibility |
| --- | --- |
| `unkernel-api` | Authenticated HTTP lifecycle management, SQLx/SQLite registry and guest process supervision |
| `unkernel-runtime` | Wasmtime instances, SMP, scheduler, guest JIT and host imports |
| `unkernel-kernel` | Prepare kernel Wasm with Binaryen and export the scheduler’s unwind memory |
| `unkernel-disk` | Raw image I/O and ephemeral write overlays |
| `unkernel-net` | User-mode networking, Wisp, native Tailscale, managed backends and Ethernet framing |
| `unkernel-vsock` | Guest vsock streams, kwtty loopback forwarding and host-directory exports over 9P2000.L |
| `unkernel-client` | Guest process, TCP and HTTP client over a Unix control socket |
| `unkernel-media` | Guest PCM playback and capture, WAV conversion and synthetic camera frames |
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
