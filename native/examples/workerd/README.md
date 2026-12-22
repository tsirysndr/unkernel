<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Run Unkernel sandboxes inside self-hosted workerd

The existing Unkernel SSH gateway authenticates the user's key. The coordinator assigns its owner ID to a worker. On this backend, a Durable Object runs the selected WebAssembly kernel in V8 and opens guest terminals over WebSockets. A second Durable Object stores the worker identity and owner-to-machine mapping. Reconnecting with the same SSH key returns to the same sandbox.

New BYOC enrollments use the released workerd runtime with local SQLite storage. Run `curl -fsSL https://ssh.tsiry-sandratraina.com/agent.sh | sh` on the private worker. The shell installer verifies and launches the Rust worker agent. The agent enrolls the worker, prepares its tools and guest assets, and supervises the API and SSH tunnel. Workerd uses Bun for host helpers. Workerd loads the kernel bundle directly. Existing Wasmtime registrations retain their runtime and disks. To enroll a new native worker explicitly, pass `sh -s -- --runtime wasmtime` to the installer pipeline.

See the [cluster architecture diagram](ARCHITECTURE.md) for the gateway, runtimes, and storage paths.

## Start a local worker and gateway

From the repository root, prepare the Linux kernel bundle at `vendor/build/bundle/unkernel.wasm` and the Alpine EROFS image at `vendor/build/distro/alpine.erofs`. The bundle must include its initramfs and sparse data disk template. The launcher indexes installed profiles and reads immutable guest images from a read-only disk binding. It requires Bun and workerd. The integration test used workerd 1.20261207.1.

```sh
cargo build --release -p unkernel-ssh --bin unkernel-gateway
umask 077
mkdir -p vendor/build/workerd
openssl rand -hex 32 > vendor/build/workerd/api-token
export UNKERNEL_API_TOKEN="$(cat vendor/build/workerd/api-token)"
npm exec --yes --package=workerd@1.20261207.1 -- native/examples/workerd/serve.sh
```

Generate the token once. In a second terminal, use the same token and create a dedicated gateway configuration. Keep the gateway database, host key, and workerd state directory across restarts.

```sh
export UNKERNEL_API_TOKEN="$(cat vendor/build/workerd/api-token)"
cat > vendor/build/workerd/gateway.toml <<'TOML'
listen = "127.0.0.1:2222"
api = "http://127.0.0.1:7781"
guest = "alpine"
guest-username = true
cpus = 1
memory-mib = 512
network = false
host-key = "ssh_host_ed25519_key"
gateway-database = "gateway.sqlite3"
TOML
target/release/unkernel-gateway join --config vendor/build/workerd/gateway.toml http://127.0.0.1:7781
target/release/unkernel-gateway ssh-server --config vendor/build/workerd/gateway.toml
```

Connect from a third terminal.

```sh
ssh -p 2222 alpine@127.0.0.1
```

For a separate coordinator, bind the worker on a private encrypted network with `serve.sh --socket-addr=api=PRIVATE_IP:7781`. Set `UNKERNEL_WORKER_TOKEN` on the coordinator to this worker's API token. Use the coordinator's existing gateway config and run `unkernel-gateway join --config PATH http://PRIVATE_IP:7781`. Every gateway that handles the profile needs a route to this address. The worker accepts installed profiles that match its configured CPU count and memory size. Set the gateway profile to `network = true` to enable the guest network.

## Remote block disks

A self-hosted worker can boot from an immutable image served by the Rust remote disk provider. It can also attach a writable export to an existing sandbox instance. Both use lazy byte-range I/O over a persistent TCP connection.

For example, start a provider for Alpine and another for an existing raw data disk in separate terminals.

```sh
cargo build --release -p unkernel-remote-disk
target/release/unkernel-remote-disk vendor/build/distro/alpine.erofs --listen 127.0.0.1:10809
target/release/unkernel-remote-disk /path/to/volume.raw --write --listen 127.0.0.1:10810
```

Set `UNKERNEL_WORKERD_REMOTE_DISKS` to a JSON file before running `serve.sh`. Either section can be omitted. Replace the placeholders with the SHA-256 of the exported image and the 64-character instance ID returned by the worker API.

```json
{
  "images": {
    "alpine": {
      "uri": "ukdisk://127.0.0.1:10809",
      "digest": "<sha256-of-alpine.erofs>"
    }
  },
  "writable": {
    "<sandbox-instance-id>": "ukdisk://127.0.0.1:10810"
  }
}
```

For remote-only Linux images, point `UNKERNEL_WORKERD_IMAGES` at an existing empty directory. Local profiles can coexist with remote ones. Keep the contents of each base export immutable for the lifetime of its digest. BSD sandboxes pinned to a retired base still use the retained local image. XNU additionally reads its local UUID and kexts. Zircon uses a ZBI and has no block disk attachment.

On Linux the remote data disk appears as `/dev/wdc`, after the distro and SQLite-backed system disks. Guest writes and flushes go to the assigned provider. Stop the sandbox before changing its disk assignment and restart the worker to reload the file. Manage the volume's backups and lifetime at the provider. Branching and disk sharing are disabled for instances with an assigned writable export because SQLite checkpoints exclude this external volume.

### Dashboard-managed disk servers

Set `UNKERNEL_WORKERD_VOLUME_PROVIDER` to the absolute path of the release-built
`unkernel-remote-disk` executable before starting a standalone worker with
`serve.sh`. Register the worker with the SSH coordinator. The gateway advertises
**Disks** and a sandbox’s **Attach disk…** action when that worker reports the
capability. Dashboard disks are separate from operator-configured exports.

Select a disk server in **Disks** to create a sparse volume with a managed filesystem
(1–32 GiB, up to eight per SSH owner on that worker). A sandbox can attach multiple
volumes from the same or different servers. Attaching starts or restarts the sandbox and waits for its filesystem mount.
Detach disks while stopped. On workerd Linux the first managed disk is `/dev/wdc`,
followed by the others in attachment order. Only format a newly
created blank disk. An existing filesystem can be mounted again in another
stopped disk-capable sandbox after detaching. The picker polls registered providers, including your enrolled private workers. Private servers are visible only to their enrolling SSH key. Local attachments use the UKDISK loopback socket.
A remote disk's reads pass through a read cache in the compute node's memory,
256 MiB per disk by default (`UNKERNEL_VOLUME_READ_CACHE_MIB`, `0` disables
it): the sandbox is the disk's only writer, so a chunk fetched once is served
from memory until the sandbox overwrites it, across its restarts, and
sequential reads fetch up to 2 MiB ahead within the stream's request window.
The cache is dropped when the disk is detached.

For a tested kernel and guest image, configure the gateway environment with
`UNKERNEL_VERIFIED_DISK_FORMATS='{"<compute-node-id>":{"<guest-profile>":["zfs","btrfs"]}}'`.
List only formats that passed a cold boot with that profile, and revalidate on
kernel or image replacement. Linux defaults to Btrfs. FreeBSD supports ZFS and UFS2. NetBSD and OpenBSD use their native FFS defaults. Creating a disk from the dashboard requires a filesystem supported by both the disk server and the sandbox. Legacy disk servers offer raw disks only through the API. New
formatted disks receive a one-time marker. Before releasing a marked disk to a guest, the provider checks the backing file for existing data beyond that marker. A disk with ambiguous contents requires inspection. The compute worker initializes the
matching disk in the guest and mounts it at `/data/uk_<disk-id>` on boot.
On an OpenBSD VM, an initialized FFS disk containing a verified copy of
`/usr` can instead mount at `/usr` using a single `DUID.a /usr ffs rw,nodev,wxallowed,noauto 0 0`
entry in the guest’s `/etc/fstab`. The worker mounts it after the guest agent starts.
A clean stop unmounts the managed filesystem and exports its ZFS pool before releasing the disk.
Each disk has its own directory under the existing data mount. Raw volumes and
existing user-created filesystems keep their previous behavior. If formatting
is interrupted after the marker is consumed, inspect the disk before recovery.
**Copy mount command** retries the mount from a guest shell. BSD workerd guests run the mount hook through the login terminal with noninteractive sudo.

A disk server built with `--features postgres` can also keep a dashboard disk
in a PostgreSQL database instead of a local sparse file. Through the worker
API, add `"backing": "postgres://user:password@host/database"` to the
`create` or `create-formatted` request: the provider creates the volume
`<backing>#<disk-id>`, the manager writes the formatting marker through a
short lease, and every later attachment starts the provider in attachment
mode on that URL, so the sandbox's writes go to the database (the provider's
[PostgreSQL volumes](../../crates/remote-disk/ARCHITECTURE.md#postgresql-volumes)).
Such a disk does not count against the worker's local space beyond its SSD
cache, its marker is trusted without the local blank-disk scan, and deleting
it removes the manager's record and cache while the rows stay in the database
for the administrator. The URL, with its password, is stored in the manager's
database. Each attachment keeps the disk's clean blocks in `cache/<disk-id>`
beside the manager's database, so a restarted sandbox reads them locally;
`UNKERNEL_VOLUME_PG_CACHE_SIZE` sets its limit (256 MiB by default, `0`
turns it off).

The Linux guest needs util-linux (including `wipefs`, `blkid`, `findmnt`,
and `sfdisk`), plus `btrfs-progs` or OpenZFS tools and the corresponding
kernel driver. Run `UNKERNEL_TEST_VOLUME_FS=zfs UNKERNEL_TEST_VOLUME_GUEST=alpine
python3 test/workerd/managed-volumes.py` against a disposable matching workerd
image, or select `btrfs`. This test checks that the worker mounts the assigned
filesystem, writes and syncs a file, then detaches and reads it in a fresh guest.

For cross-worker attachments, the gateway authorizes the volume and sandbox and
the provider acquires its exclusive writer lease. Where both machines have a
running Tailscale TUN interface, the compute worker first tries the registered
shared provider's Tailscale IPv4 address and a one-use ticket on an ephemeral
port. Allow worker-to-worker TCP on the tailnet to use this path. If the
direct connection cannot be established, both workers open outbound secure
WebSockets to the gateway. BYOC disk servers reached through an SSH tunnel use
this relay. The guest uses the same block device in either case.

Both paths carry binary frames on a persistent stream. Up to four reads can be
outstanding. Writes and flushes wait for earlier replies. The provider requires
a grant renewal every 15 seconds and cuts off access when its 45-second grant
expires. Losing an established stream fails the attachment and preserves the
writer fence. The worker never retries a possibly acknowledged write on a new
connection. Older workers negotiate the per-request HTTPS/JSON protocol.

Set `UNKERNEL_DISK_DIRECT=0` on the compute disk manager to force the binary
relay on the next open. With multiple public gateways behind a load balancer,
set `UNKERNEL_VOLUME_RELAY_ORIGIN` on each gateway to its own routable HTTPS
origin so the provider callback reaches the instance that accepted the compute
connection. The default is `UNKERNEL_WORKSPACE_ORIGIN`.

Removing a sandbox leaves
its volumes available. Checkpoints contain only the sandbox system disk. A live
RAM fork is unavailable while an external disk is attached.

The capacity helper stores private raw files and an ownership and assignment
database under `$UNKERNEL_WORKERD_DIR/volumes` (or the default runtime
directory). Preserve this directory together with worker state. Disk creation
leaves a GiB of free space and accounts for unwritten capacity in this volume
directory. Other applications on the host can still consume space.

At boot the helper starts a Rust provider on a separate loopback port for each
attached disk. Each connection capability stays inside the worker. A single
sandbox assignment per disk, an exclusive OS file lock, and a persistent writer lease
prevent competing writers. A clean stop syncs the guest, flushes the external
disk and waits for the provider to exit before releasing its lease. An uncertain
shutdown leaves the volume in **Recovery required**. For operator recovery,
stop the worker and its volume providers, back up the raw file and its metadata,
check or repair the guest filesystem offline, then clear only the verified
volume’s lease in `volumes.sqlite` before restarting the worker. Clearing a
lease on a live worker is unsafe.

Use loopback or a private encrypted route for raw TCP. The provider also offers an authenticated WebTransport bridge that exposes a local TCP endpoint. See the [remote disk architecture](../../crates/remote-disk/ARCHITECTURE.md).

With the provider binary, local Alpine test image, Bun and workerd available, run `python3 test/workerd/remote-disk.py` from the repository root to exercise a guest write, flush, clean stop and cold readback.

## S3-backed failover for a compatible group of workers

The experimental workerd cluster can recover a sandbox's committed SQLite state on a second host. Set `WORKERD_CLUSTER_UPLOAD_KIB_PER_SEC` to the minimum sustained snapshot upload rate in KiB/s on workers with limited upstream bandwidth. The default is 1024. Each member needs the same kernel, image contents, profile settings, API token and worker JavaScript bundle. Build the bundle once and distribute it to the members. Keep each member's state directory on its own persistent local disk.

```sh
bun build js/workerd/worker.js --target=browser --external=kernel.wasm --external=cloudflare:sockets --outfile=/tmp/unkernel-worker.js
export UNKERNEL_WORKERD_BUNDLE=/tmp/unkernel-worker.js
export WORKERD_CLUSTER_BUCKET=s3://your-bucket/unkernel-pilot
export WORKERD_CLUSTER_KEY_FILE=/run/secrets/unkernel-cluster-key
export AWS_REGION=us-east-1
export AWS_CREDENTIALS_FILE=/run/secrets/unkernel-s3-credentials
export UNKERNEL_WORKERD_CLUSTER_ADDR=100.64.0.10:7000
native/examples/workerd/serve.sh --socket-addr=api=100.64.0.10:7781
```

Use each member's Tailscale address for both listeners. Generate one shared 32-byte key with `openssl rand -hex 32`. The AWS credentials file takes `AWS_ACCESS_KEY_ID=...` and `AWS_SECRET_ACCESS_KEY=...` lines. Set `AWS_ENDPOINT_URL` for a compatible object store. Use an independent bucket or prefix and a fresh cluster state directory. Existing standalone sandboxes require explicit migration. The default cluster directory has a `-cluster` suffix.

Register one stable API address for the group with the Unkernel coordinator. Route that address to healthy members using the cluster listener's `/ready` endpoint. The registry and slot limit are shared across the group. Allow enough capacity on the surviving member to run its guests after a failure. Keep privately owned BYOC workers in separate trust domains.

After a crash, SSH can cold-boot the same instance on a surviving host and recover flushed guest files. Open connections and uncheckpointed guest RAM are lost. The shared object store must remain reachable when a compute host fails. [workerd cluster guide](https://workerd.dev/docs/cluster/)

On 2026-12-08 a one-vCPU Debian pilot used Linux and macOS workers over Tailscale with a dedicated MinIO bucket. After SIGKILL of the Linux worker and redirection of the test gateway to macOS, the same instance ID was available at 21.3 seconds. SSH read the synced file at 29.7 seconds and Rex listed sessions at 33.3 seconds. A Rex terminal command also verified the file. Five file writes with `dd conv=fsync` took 45–55 ms each, including command overhead. The object store stayed online during the test.

## Guest profiles

The Linux worker discovers Alpine, Debian, NixOS, Ubuntu, Fedora, Alma, Rocky, Arch, Gentoo, openSUSE and Slackware images in `vendor/build/distro`. Debian tool images use the gateway usernames `codex`, `claude`, `opencode`, `kiro`, `hermes` and `openclaw`. Supply `NAME.erofs` or `profiles/NAME.erofs`. Only installed images pass admission. Set `UNKERNEL_WORKERD_IMAGES` to use a different image directory.

For another kernel, launch a separate worker on its own private address or port and register it with the coordinator. Each kernel family has a separate default state directory. Keep this directory stable across restarts.

```sh
UNKERNEL_WORKERD_OS=freebsd native/examples/workerd/serve.sh --socket-addr=api=127.0.0.1:7782
```

FreeBSD, NetBSD and OpenBSD use the respective built kernel and root image under `vendor/build/OS`. XNU uses the host-supplied APFS image, UUID and kext bundle under `vendor/build/xnu`. Zircon uses `vendor/build/zircon/debian.zbi` as the Starnix boot image. Use the same memory allocation in the gateway profile and worker. XNU defaults to 2048 MiB and Zircon to 1920 MiB.

## Memory and storage

| Setting | Default | Purpose |
| --- | --- | --- |
| `UNKERNEL_WORKERD_MEMORY_MIB` | 512 on Linux and BSD | RAM allocated per kernel. Match the gateway's `memory-mib` to this value. |
| `UNKERNEL_WORKERD_SLOTS` | 2 | Maximum registered sandboxes on the worker. Allow host RAM for all guest allocations, V8, images and filesystem caches. |
| `UNKERNEL_WORKERD_DIR` | `vendor/build/workerd` | Runtime files and durable state. Choose a persistent local filesystem. |

The verified 512 MiB configuration uses the stock self-hosted binary. The guest sees slightly less usable memory after kernel reservations. Other sizes depend on the kernel and available host memory.

The Linux distro image is shared and read-only. Linux data disks and writable BSD and XNU roots store their changed 4 KiB blocks in a per-sandbox SQLite database under `state/`. Guest flushes commit the changed blocks. Run `sync` before deliberately interrupting the worker. A process restart cold-boots the kernel on the next SSH claim. Committed files and worker identity survive. In-memory shells and running commands end. Keep the entire state directory together with its matching assets when moving or backing up a stopped worker. A different data disk template is rejected on mount.

## Scope and verification

Linux and BSD-family guests open an independent PTY for each terminal tab. Zircon uses its shared serial console and an ephemeral Starnix filesystem. Rebuild its Debian ZBI to include the guest monitor helper. The workspace monitor streams guest samples over SSE. The host capacity endpoint reports available worker resources to the dashboard. A separate SSH key receives a separate sandbox. The backend implements coordinator admission, SSH claims, daily wall-clock leases, boot logs and interactive terminals. Daily allowance starts at first claim and includes elapsed time during a worker outage. Slots count allocated sandbox instances. The dashboard can start, stop, restart, delete instances and branch kernels that expose checkpoint support. A live branch copies the running kernel checkpoint and the changed disk blocks into a separate Durable Object. Deleting the branch removes both.

Rex uses the installed guest server through vsock on Linux, FreeBSD, XNU and Zircon. OpenBSD and NetBSD are SSH-only. Linux guests with Herder installed can enroll through the dashboard and use SSH loopback forwarding. To enable managed networking, set `UNKERNEL_WORKERD_ENROLL_SSH` to the SSH alias for the gateway enrollment helper. Configure its existing forced-command key and known host key on the worker. The helper registers each sandbox with Headscale and the guest receives a private address and DNS name. Kernels built with the kwemu JIT compile hot guest code to WebAssembly on each vCPU. CPU 0 compiles through workerd’s Wasm compiler binding. For untrusted multi-tenant workloads, place the runtime inside an independently isolated host environment. [Cloudflare's workerd security guidance](https://github.com/cloudflare/workerd#security)

With Bun, workerd, Python 3, OpenSSH, the gateway binary, and the boot assets available, run the checks from the repository root.

```sh
npm exec --yes --package=workerd@1.20261207.1 -- sh test/workerd/disk.sh
npm exec --yes --package=workerd@1.20261207.1 -- python3 test/workerd/ssh.py
```

The SSH check creates temporary keys, registers a worker with a local coordinator, writes and syncs a file through SSH, checks a second key's filesystem, kills workerd, and reads the saved file through SSH after restarting the process.

## Build the custom workerd for SMP

The workerd source changes live in [the runtime patch](runtime/patches/0001-host-secondary-sandbox-cpus.patch). It adds the secondary CPU binding to workerd. The preparation script checks the exact upstream revision, applies the patch, and bundles the secondary CPU JavaScript from this Unkernel checkout into a generated C++ include. Use Bun, Python 3 and the upstream workerd build prerequisites.

```sh
git clone --branch v1.20261207.1 --depth 1 https://github.com/cloudflare/workerd ../workerd-smp
python3 native/examples/workerd/runtime/prepare.py ../workerd-smp
(cd ../workerd-smp && bazelisk build -c opt //src/workerd/server:workerd)
export PATH="$(cd ../workerd-smp/bazel-bin/src/workerd/server && pwd):$PATH"
export UNKERNEL_WORKERD_CPUS=2
```

Match the gateway CPU count to the worker and supply a Linux bundle with its SMP kernel. With the patched binary on your PATH, run `UNKERNEL_WORKERD_CPUS=4 python3 test/workerd/ssh.py` to check that Alpine reaches a shell with four online vCPUs. The secondary CPU binding is experimental.

### Cold disk transfers

A staged transfer preserves the SSH owner, public instance ID and sandbox name across runtimes. Stop the native guest and acquire its relocation export before reading its raw disk. Keep the source fenced until the destination has passed its shell and private network checks.

Run `runtime/cold_disk.py pack --template BASE RAW DIRECTORY` for Linux. Use the compressed data disk template embedded in the destination kernel for `BASE`. For a writable BSD root, omit `--template` and supply the destination's immutable root image. The tool writes only the blocks that differ from the base. For a private Zircon boot image, use `runtime/cold_disk.py pack-zbi ZBI DIRECTORY`. The worker preserves that image in the sandbox’s Durable Object and verifies its digest on boot.

Stage the resulting directory under `$UNKERNEL_WORKERD_DIR/imports/OWNER/INSTANCE/`. Place a `machine.json` beside `disk.json` with the native owner, instance, guest, name, CPU count (`cpus`), RAM in MiB (`memory`), network flag, daily allowance (`seconds`), UTC day number (`day`), seconds already used (`used`), immutable guest image SHA-256 (`image`) and the SHA-256 of `disk.json` (`manifest`). Send an authenticated `POST /v1/cold-import/OWNER/INSTANCE` until the worker returns `{"ready":true}`. Retries resume from the last committed chunk. If the source resumed after an interrupted migration, fence it again, pack a fresh disk, and set `replaces` in the new `machine.json` to the SHA-256 of the prior `machine.json`. The worker accepts this replacement only while the previous import is pending and writes it into a fresh object. The imported instance starts on an explicit start or claim.

During staging, an empty `imports/pause-admission` file defers new SSH placements. Existing allocated owners and the authenticated importer can still use the worker.

For rollback, use `runtime/cold_disk.py export [--template] BASE SQLITE NEW_RAW` with a consistent SQLite snapshot of the stopped object's disk, including its WAL. For a cluster-backed object, verify recovery from object storage into a fresh local cache before relying on a rollback copy. Verify the exported filesystem and boot the restored disk under Wasmtime before changing a production route.

### Bring your own disk server

In **Private workers**, select **Private disk server**. Run the displayed
enrollment command on your Linux or macOS storage host with Bun and the OpenSSH
client on PATH. The agent package includes the disk provider. Use an agent release that includes
the storage runtime. The agent installs the usual background service and opens
an outbound SSH tunnel. Storage-only enrollment skips guest kernels and OS
images. In **Disks**, select the enrolled server by name, create a volume, and
attach it to a stopped sandbox. Keep the disk server online while attached.
Storage-only agents keep volumes under
`~/.local/state/unkernel-storage/storage/volumes` by default.
