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
    Backend --> Custom["Application backend"]
```

For self-hosted workerd, see [remote block disks](../../examples/workerd/README.md#remote-block-disks).

## Attach a disk

From the repository root, serve an existing raw image on loopback. The server defaults to read-only. In a second terminal, boot the native runner using the export as the distro disk.

```sh
cargo run --release -p unkernel-remote-disk --bin unkernel-remote-disk -- vendor/build/distro/alpine.erofs
cargo run --release -p unkernel --bin unkernel -- boot vendor/build/bundle/unkernel.wasm ukdisk://127.0.0.1:10809
```

For a data disk, serve a **separate, already formatted** kwdata image with `--write --listen 127.0.0.1:10810` and pass `--persist-disks --data ukdisk://127.0.0.1:10810` to the runner. The lower-level `run --disk ukdisk://127.0.0.1:10809:ro` path also accepts exports. No host kernel NBD module or elevated privileges are needed.

## WebTransport

Build the optional bridge and provider with `cargo build --release -p unkernel-remote-disk --features webtransport --bins`. Set `UKDISK_TOKEN` to the same randomly generated secret on both hosts, using at least 32 printable ASCII characters. The provider needs a TLS certificate and private key for its hostname. The bridge verifies the certificate using the system trust store. For a private CA, set `UKDISK_CA_PEM` on the bridge to its root certificate file. This scopes trust for that bridge to the chosen CA.

```sh
# Storage host
target/release/unkernel-disk-wt serve 0.0.0.0:4433 disk.img cert.pem key.pem --write

# Runner host
target/release/unkernel-disk-wt bridge 127.0.0.1:10810 https://storage.example.org:4433/disk
```

Attach the runner to `ukdisk://127.0.0.1:10810`. The bridge exchanges a bearer credential during HTTP/3 CONNECT and carries disk frames on a bidirectional stream. The local TCP socket grants access to processes that can reach it. Use a trusted runner host. Plain TCP is intended for loopback or a separately authenticated tunnel. The WebTransport endpoint currently serves native clients. The Try browser disk driver uses its own storage path.

## Ordering and failure semantics

- The synchronous native callback holds a connection mutex during each frame. This keeps the guest thread model intact and avoids nesting Tokio runtimes. The server handles different clients on independent Tokio tasks. Each connection permits one outstanding request, so a small read costs one network round trip.
- Reads can share an export. One connection at a time can acquire the write lease. The lease lasts until its server task exits. Readers can observe ongoing writes. Use an immutable export for a reproducible base or snapshot. Run one provider per writable backing image.
- Writes acknowledge backend completion. Flush waits for all earlier writes on that connection and calls the backend durability barrier. File I/O runs on Tokio’s blocking pool using positional reads and writes. Normal writes can complete in the host page cache.
- The server limits active connections to 64 and transfers to 1 MiB per request. It reuses a buffer per connection, validates offset arithmetic and rejects out-of-range operations. Larger client calls split into frames. An error can leave preceding frames applied.
- A transport error invalidates the client connection. An interrupted write has an unknown outcome. Reopen explicitly after recovery. Per-guest snapshot writes use the existing private RAM overlay. Persisted native machine checkpoints still require local images.
- Implement `Backend` with stable size, access mode and asynchronous read, write and flush methods. The server lends ownership of a reusable buffer to the backend across each await. A read must return exactly the requested length. See the custom backend in [provider.rs](tests/provider.rs).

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
