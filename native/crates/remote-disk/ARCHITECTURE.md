<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# Native remote disk

A guest sees an ordinary Unkernel block device. Its host sends byte-range requests to a fixed-size export. Only requested bytes cross the network. One provider process serves one image or one implementation of the Rust `Backend` trait.

```mermaid
flowchart LR
    Guest["Guest filesystem / kwblk"] --> Disk["Native Disk"]
    Guest --> Workerd["workerd block adapter"]
    Workerd --> TCP
    Disk -->|ukdisk://host:port| TCP["Persistent TCP"]
    Disk -->|ukdisk://127.0.0.1:port| Bridge["Local bridge"]
    Bridge -->|Authenticated HTTP/3, one reliable stream| WT["WebTransport / Quinn"]
    TCP --> Session["Tokio disk session"]
    WT --> Session
    Session --> Backend["Backend"]
    Backend --> File["FileBackend: positional I/O, sync_data"]
    Backend --> S3["Optional S3Backend: sparse chunk objects in S3 or R2"]
    Backend --> Journal["Optional durable local journal"]
    Journal -->|Tokio uploader| S3
    S3 --> Cache["Optional bounded SSD read cache"]
    Backend --> PG["Optional PgBackend: one row per 4 KiB block"]
    PG -->|one transaction per epoch, durable at flush| Postgres["PostgreSQL"]
    Backend --> Custom["Application backend"]
```

The provider can execute four independent reads concurrently on one connection and returns their replies in request order. A write or flush waits for preceding reads. Existing clients that send one request at a time use the same wire protocol.

For self-hosted workerd, see [remote block disks](../../examples/workerd/README.md#remote-block-disks).

## Attach a disk

From the repository root, serve an existing raw image on loopback. The server defaults to read-only. In a second terminal, boot the native runner using the export as the distro disk.

```sh
cargo run --release -p unkernel-remote-disk --bin unkernel-remote-disk -- vendor/build/distro/alpine.erofs
cargo run --release -p unkernel --bin unkernel -- boot vendor/build/bundle/unkernel.wasm ukdisk://127.0.0.1:10809
```

For a data disk, serve a **separate, already formatted** kwdata image with `--write --listen 127.0.0.1:10810` and pass `--persist-disks --data ukdisk://127.0.0.1:10810` to the runner. The lower-level `run --disk ukdisk://127.0.0.1:10809:ro` path also accepts exports. No host kernel NBD module or elevated privileges are needed.

## S3 and Cloudflare R2 volumes

Build the provider with `cargo build --release -p unkernel-remote-disk --features s3`.
Use an existing bucket and a separate prefix per disk. Configure the provider with
`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` and `AWS_REGION`. Temporary AWS
credentials also use `AWS_SESSION_TOKEN`. For R2 set the endpoint and region:

```sh
export AWS_ENDPOINT_URL="https://${R2_ACCOUNT_ID}.r2.cloudflarestorage.com"
export AWS_REGION=auto
```

Set `R2_ACCOUNT_ID` to your R2 account ID first. For AWS S3 use the bucket's
region and omit the endpoint override. For a local HTTP test endpoint only, set
`AWS_ALLOW_HTTP=true`. Supply credentials through the provider environment.

```sh
# First launch: create a blank sparse disk using the configured capacity.
export UKDISK_DEFAULT_SIZE=500GiB
target/release/unkernel-remote-disk s3://my-bucket/volumes/dev --write --create
# Subsequent launches: open the same disk. Omit --write for read-only access.
target/release/unkernel-remote-disk s3://my-bucket/volumes/dev --write
```

The built-in default for `--create` is 500 GiB. Use `--create-size 2GiB` instead for a per-volume override. Both settings accept bytes, MiB or GiB. Opening an existing volume uses its recorded capacity.

Attach `ukdisk://127.0.0.1:10809` as usual. Creation requires a positive byte size
divisible by 512. Format the blank disk for its intended use or populate it through
the block interface. An existing raw image object is a different format. The
WebTransport provider accepts the same volume URI and flags when built with
`--features s3,webtransport`. Only the provider needs bucket credentials.

A 32-byte `volume` object records the format, capacity and chunk namespace.
Missing 64 KiB chunks read as zero. Writable providers cache up to 64 MiB of
clean chunks and holes in memory. Reads spanning chunks can fetch 16 objects
concurrently. Read-only providers use uncached range requests so they can see a
writer’s published updates.

A writable provider reads ahead of sequential reads: the window starts at four
chunks (256 KiB) after the read and doubles to 64 chunks (4 MiB) while reads
stay sequential; a jump resets it. Up to eight speculative GETs run besides the
demand window, each under its chunk's lock, so a demand read of a chunk being
fetched ahead waits for it and a write cannot be overtaken by it.
`--no-readahead` turns it off.

For a writable provider, pass `--s3-cache /var/cache/ukdisk/dev` to keep clean
chunks across guest and provider restarts. `--s3-cache-size 512MiB` sets the
cached payload limit (the default is 512 MiB per configured directory).
The cache grows on demand and SQLite needs additional space for its pages and
transactions. Each 64 KiB chunk maps to a fixed slot. A collision evicts the
previous occupant. Missing objects are cached only in RAM.

When the SSD cache opens empty, the provider looks for up to 32 allocated
64 KiB chunks at the beginning of the object listing and starts downloading
them in the background, with up to 16 concurrent GETs. Discovery has a
two-second budget. Downloads overlap guest boot and use separate permits from
ordinary reads. A read that needs a selected chunk joins its download; a write
invalidates the corresponding speculative result. Only demanded chunks enter
the SSD cache. Each cold open may read up to 2 MiB speculatively, bounded also by
the configured cache size. Use `--no-s3-prefetch` to skip this work on a metered
connection or for workloads that start far from the beginning of the disk.

On open, the provider lists objects under the volume's chunk prefix and compares
the saved ETags and available versions before accepting cached bytes. Changed
or deleted chunks are evicted. Listing adds startup latency and can take
multiple requests for large volumes. A checksum is checked when reading local
payloads. An I/O error in an active cache causes the provider to bypass it.
Use a separate private directory per volume. The cache can be discarded when
the provider is stopped. The write-back journal holds pending writes and must
be preserved. Both options can be used together.

By default, writes wait for each object PUT. To enable background uploads on
either TCP or WebTransport, add a persistent journal directory to the server:

```sh
unkernel-remote-disk s3://my-bucket/volumes/dev --write --s3-journal /var/lib/ukdisk/journals/dev
```

The provider commits each write to a local SQLite WAL before acknowledging it,
with normal syncing: the commit survives a crash of the process, and the WAL is
synced at checkpoints rather than on every write. Reads include pending writes
immediately. A Tokio task groups up to 256 patches by chunk, preserves their
write order, and uploads up to 32 chunks at once. Partial updates conditionally
replace the previous chunk. After all uploads in a batch succeed, the task
retires those journal entries. Failed uploads retry with backoff. At 8,192
pending patches (at most 512 MiB of payload), the server rejects additional
writes that would exceed the limit. Reserve additional space for SQLite and its
WAL.

A successful **flush** means all preceding writes reached object storage. Until
then, losing the journal disk, or power, can lose acknowledged writes. After a process
restart, reopen the same prefix with the same journal directory to resume
uploads. Flush before moving the volume to another host or switching modes.
Keep the journal on persistent local storage and run one writable provider per
volume. The journal lock protects processes using that directory on the same
host. The endpoint must support conditional PUT and permit object reads and
writes plus the listing permission required to return 404 for missing keys.
Quiesce and flush the writer before copying the prefix for backup.

This arrangement follows the local-cache, background-upload, explicit-flush
design of [Fly.io's Sprites Block Device](https://fly.io/blog/sprites-block-device/).
The existing UKS3VOL1 manifest and chunk names remain compatible with
write-through providers.

## PostgreSQL volumes

Build the provider with `cargo build --release -p unkernel-remote-disk --features postgres`.
A volume is named by the fragment of an ordinary connection URL, so one
database holds many volumes:

```sh
# First launch: create a blank 500 GiB volume (UKDISK_DEFAULT_SIZE or --create-size).
target/release/unkernel-remote-disk 'postgres://user:password@db.example.org/disks#dev' --write --create
# Or create a volume from an existing raw image, then serve it.
target/release/unkernel-remote-disk 'postgres://user@127.0.0.1/disks#alpine' --write --import vendor/build/distro/alpine.erofs
# Subsequent launches open the volume. Omit --write for a reader.
target/release/unkernel-remote-disk 'postgres://user@127.0.0.1/disks#alpine'
```

Attach `ukdisk://127.0.0.1:10809` as usual. `--import` also works for S3
volumes. The connection URL accepts the usual libpq parameters
(`?sslmode=require`); TLS uses the webpki roots. The role needs `CREATE` on
the schema the first time, and `SELECT` on `ukdisk_volumes` and the block
table for reading.

`ukdisk_volumes` records each volume's name, size, block size, format and a
generation counter. Each volume has its own table, `ukdisk_blocks_<id>`, with
one row per written 4 KiB block: `idx bigint PRIMARY KEY, data bytea`. Zero
blocks have no row, so a fresh or trimmed volume costs nothing. The index
key is the bare block number, so the B-tree stays small and a sequential
read is one range scan. Blocks are stored inline in their heap page
(`STORAGE MAIN`): a block read is one index probe and one heap page, never
a TOAST lookup, and a block write is one row version. Compressible blocks
are compressed (lz4 where the server has it) and pack several to a page;
an incompressible block takes a whole 8 KiB page, so a volume of already
compressed data occupies about twice its size, against 1.4 times when
stored out of line. The fill factor leaves room for HOT updates, and the
table vacuums early because overwrites create dead rows quickly.

Reads consult the pending writes, then a direct-mapped cache of clean blocks
(`--pg-cache-size`, 128 MiB by default), then the SSD cache if one is set, then
the pool (`--pg-connections`, 16 by default). A request spanning many blocks
runs up to eight queries of 64 blocks concurrently, each a `BETWEEN` range scan
when the missing blocks are contiguous and an `= ANY` probe otherwise.

Sequential reads fetch ahead in the background: the window starts at 64 blocks
(256 KiB) after the read and doubles to 2,048 blocks (8 MiB) while reads stay
sequential; a jump resets it. A read of a block that a readahead task is
fetching waits for that task instead of querying again. `--no-readahead` turns
it off.

`--pg-cache-dir DIR` keeps clean blocks on the local SSD across restarts
(`--pg-cache-dir-size`, 1 GiB by default): a SQLite table direct-mapped by
block index, each block checksummed, holes stored as empty rows. The cache
records the volume's generation, which every commit bumps. A provider that
reopens the directory keeps the blocks only if the volume is still at the
recorded generation, so a commit by any other provider in between empties it.
The committer passes its own blocks and each new generation through the same
ordered queue as fetched blocks, and a fetch that raced a commit is not saved.
A reader with an SSD cache empties it on every notification. One provider
uses a directory at a time. Readers cache too: every commit
sends `NOTIFY` on the volume's channel, and a reader drops its cache when it
hears one, or stops caching if it loses the channel.

Writes are acknowledged from memory, so the guest sees local-disk latency.
The committer moves each epoch of dirty blocks to the database in one
transaction, sorted by block, as upserts of 512 rows (skipping rows whose
bytes did not change) and deletes for zero blocks. An epoch closes one
second after its first write, when 32 MiB are dirty, or when the guest
flushes. A flush commits with the server's `synchronous_commit`, while
epochs that close on their own commit with it off. The WAL flushes in order,
so the flush commit also makes every earlier commit durable, and a flush
with nothing new to commit returns at once. Consequently, the volume only
ever moves between states a real disk could have shown: the state at the
last flush, or that plus a prefix of the writes since. Losing the provider
loses at most the writes since the last flush, as a disk's volatile cache
would. Stopping it is not losing it: on SIGTERM or SIGINT every provider stops
accepting requests, ends its sessions and flushes before it exits, and an
attachment-mode provider flushes when its guest detaches. `--pg-write-through` commits each write request durably before
acknowledging it; concurrent requests share one commit. Writes wait once
64 MiB are pending, and fail if the database stays unreachable for 10 s,
as does a flush. A failed commit is retried with backoff, reconnecting if
needed, and the epoch stays visible to reads meanwhile.

One writer per volume: the committer's connection holds a session advisory
lock (`UKDI`, volume id) for its lifetime, so a second `--write` provider
is refused, on any host. Readers need no lock. Transactions give readers a
consistent view of each commit.

`--attachment` accepts PostgreSQL and S3 volumes as well as raw images, so a
worker's disk manager can serve a dashboard disk from a database
([self-hosted workerd](../../examples/workerd/README.md#dashboard-managed-disk-servers)).

## WebTransport

Build the optional bridge and provider with `cargo build --release -p unkernel-remote-disk --features webtransport --bins`. Set `UKDISK_TOKEN` to the same randomly generated secret on both hosts, using at least 32 printable ASCII characters. The provider needs a TLS certificate and private key for its hostname. The bridge verifies the certificate using the system trust store. For a private CA, set `UKDISK_CA_PEM` on the bridge to its root certificate file. This scopes trust for that bridge to the chosen CA.

```sh
# Storage host
target/release/unkernel-disk-wt serve 0.0.0.0:4433 disk.img cert.pem key.pem --write

# Runner host
target/release/unkernel-disk-wt bridge 127.0.0.1:10810 https://storage.example.org:4433/disk
```

Attach the runner to `ukdisk://127.0.0.1:10810`. The bridge exchanges a bearer credential during HTTP/3 CONNECT and carries disk frames on a bidirectional stream. The local TCP socket grants access to processes that can reach it. Use a trusted runner host. Plain TCP is intended for loopback or a separately authenticated tunnel. The WebTransport endpoint currently serves native clients. The Try browser disk driver uses its own storage path.

## bsdkrun host adapter

Build `unkernel-disk-mount` with the `mount` feature and put it on the host
PATH. A bsdkrun build with URI attachment support starts the helper for each
`--attach-disk ukdisk://HOST:PORT[:ro]`. The helper mounts a single fixed-size
file in a private temporary FUSE directory. libkrun opens that file as its
ordinary raw virtio-blk backing. Reads, writes and fsyncs use the synchronous
UKDISK client; the image is never downloaded. The guest needs only its block
driver. VM process exit closes a control pipe, which unmounts the file and
releases the connection. macOS requires macFUSE; Linux uses the host FUSE
device and the unprivileged mount helper.

## Ordering and failure semantics

- The synchronous native client assigns FIFO tickets and permits four outstanding reads on a connection. The client returns each reply to the issuing caller and waits for earlier replies before sending a write or flush. The FUSE adapter uses four reader threads with the same mutation barriers. A single dependent read still costs one network round trip.
- Reads can share an export. One connection at a time can acquire the write lease. The lease lasts until its server task exits. Readers can observe ongoing writes. Use an immutable export for a reproducible base or snapshot. Run one provider per writable backing image.
- Writes acknowledge backend completion. Flush waits for all earlier writes on that connection and calls the backend durability barrier. File I/O runs on Tokio’s blocking pool using positional reads and writes. Normal writes can complete in the host page cache.
- The server limits active connections to 64 and transfers to 1 MiB per request. It reuses a buffer per connection, validates offset arithmetic and rejects out-of-range operations. Larger client calls split into frames. An error can leave preceding frames applied.
- A transport error invalidates the client connection. An interrupted write has an unknown outcome. Reopen explicitly after recovery. Per-guest snapshot writes use the existing private RAM overlay. Persisted native machine checkpoints still require local images.
- Implement `Backend` with stable size, access mode and asynchronous read, write and flush methods. The server lends ownership of a reusable buffer to the backend across each await. A read must return exactly the requested length. See the custom backend in [provider.rs](tests/provider.rs).

## Gateway control messages

Disk clients can POST an `unkernel.disk.v1.ControlRequest` to
`/v1/workspaces/volume-access` with `Content-Type: application/protobuf` and
the attachment's bearer capability. The gateway returns a binary
`ControlResponse` on HTTP 200. Open returns the lease, size in bytes, stream
version, and optional direct endpoint. Attach, detach, renew, and release
return an empty message. Errors use the existing HTTP status codes.
The wire types and field numbers are defined in [control.proto](proto/control.proto).

The endpoint also accepts the existing JSON API. Workers start with JSON and
request a Protobuf response using `Accept: application/protobuf`. Once the
gateway replies in Protobuf, subsequent control requests to that endpoint
can use binary encoding. A JSON-only gateway continues to receive JSON.
Disk reads, writes, and flushes keep their existing transport.

Shared and private providers advertise `X-Unkernel-Disk-Control: protobuf-v1`
on their authenticated disk API. The gateway then sends `ProviderControlRequest`
to `POST /v1/workspace-disks/control`, including for relay pairing. The worker
checks the node identity and passes the binary envelope to its volume manager.
Providers without the capability keep receiving JSON. A failed operation is
returned to the caller without replay.

To regenerate the checked-in worker and gateway bindings after a schema change,
install protoc, Bun and `protoc-gen-prost` 0.5.0, then run
`native/crates/remote-disk/proto/generate.sh` from the repository root.

## Wire format

`UKDISK01` identifies a private protocol. Linux NBD tools require their own NBD protocol. Integers use unsigned big-endian encoding.

| Message | Layout |
| --- | --- |
| Client greeting | 8-byte magic, one access byte (0 read, 1 write) |
| Server greeting | Same magic, one status byte, 64-bit export size |
| Request | Opcode byte, 64-bit byte offset, 32-bit length, then payload for writes |
| Response | Status byte, then exactly the requested bytes for a successful read |

Opcodes are 1 for read, 2 for write and 3 for flush (offset and length both zero). Status 0 means success, 1 permission denied, 2 invalid range or arguments, 3 backend failure and 4 busy writer. Frames stay in request order. Closing the transport detaches the disk.

[Benchmark results and reproduction](BENCHMARKS.md).
