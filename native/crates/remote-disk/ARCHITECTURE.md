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
Missing 64 KiB chunks read as zero. Reads use HTTP byte ranges. A complete
aligned chunk write takes one PUT; a partial write reads the old chunk and
conditionally replaces it. Writes acknowledge completed PUTs, so flush has
no buffered objects to upload. A multi-chunk write can partially complete on
an error. Run one writable provider per prefix: the writer lease is local to
the provider. The endpoint must support conditional PUT for race-safe creation
and updates. Grant object read/write access to the volume prefix and the
bucket-level listing permission needed for missing keys to return 404. For a
consistent backup, quiesce the writer and copy the entire prefix.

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
