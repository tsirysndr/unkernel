<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->

# Remote disk benchmarks

## PostgreSQL volumes

Measured December 22, 2026 on an Apple M4 (macOS 15.6, Rust 1.100.0,
release build) against PostgreSQL 18.6 from Homebrew on the same host over
loopback TCP, with its default configuration (`synchronous_commit` on,
`fsync` on, `wal_sync_method` `open_datasync`, 128 MB of shared buffers).
The benchmark called the Rust backends directly on a 32 MiB volume
populated with 1 MiB writes. Each backend was opened fresh, so its first
reads missed the provider cache. Queue depth one issued 64 operations on
distinct 4 KiB blocks in a repeatable shuffled order; depth eight issued 256
operations on other blocks with eight in flight. The local baseline was a
recently written file with a warm host page cache. Each figure is one run.

| Backend                  | Operation                        | p50 ms | p95 ms |      IOPS |
| ------------------------ | -------------------------------- | -----: | -----: | --------: |
| local file               | 4 KiB first read, depth 1        |  0.007 |  0.009 |   102,196 |
| local file               | 4 KiB warm read, depth 1         |  0.006 |  0.008 |   155,987 |
| local file               | 4 KiB write, depth 1             |  0.006 |  0.008 |   135,247 |
| local file               | 4 KiB read, depth 8              |  0.030 |  0.080 |   144,892 |
| local file               | 4 KiB write, depth 8, with flush |  0.030 |  0.086 |    22,674 |
| PostgreSQL write-back    | 4 KiB first read, depth 1        |  0.082 |  0.114 |    10,279 |
| PostgreSQL write-back    | 4 KiB warm read, depth 1         |  0.001 |  0.001 | 1,001,299 |
| PostgreSQL write-back    | 4 KiB write, depth 1             |  0.000 |  0.002 | 1,613,432 |
| PostgreSQL write-back    | 4 KiB read, depth 8              |  0.275 |  0.414 |    22,614 |
| PostgreSQL write-back    | 4 KiB write, depth 8, with flush |  0.000 |  0.002 |   109,443 |
| PostgreSQL write-through | 4 KiB first read, depth 1        |  0.089 |  0.122 |    10,152 |
| PostgreSQL write-through | 4 KiB warm read, depth 1         |  0.001 |  0.001 | 1,021,956 |
| PostgreSQL write-through | 4 KiB write, depth 1             |  0.127 |  0.322 |     5,340 |
| PostgreSQL write-through | 4 KiB read, depth 8              |  0.150 |  0.264 |    34,895 |
| PostgreSQL write-through | 4 KiB write, depth 8             |  0.255 |  0.383 |    28,407 |

| Backend                  | Final flush after 64 writes (ms) | Write IOPS with flush | 1 MiB sequential read (MiB/s) | 1 MiB sequential write with flush (MiB/s) |
| ------------------------ | -------------------------------: | --------------------: | ----------------------------: | ----------------------------------------: |
| local file               |                           16.632 |                 3,742 |                         7,794 |                                     2,167 |
| PostgreSQL write-back    |                            2.054 |                30,575 |                         1,527 |                                       616 |
| PostgreSQL write-through |                            0.000 |                 5,340 |                         2,179 |                                       748 |

A write-back write costs a memory copy; the flush that follows 64 of them
is one transaction and one WAL flush. Write-through pays a durable commit
per request, and at depth eight the committer merges concurrent requests
into one commit, which is why its throughput rises with depth. A cached
read costs about a microsecond; an uncached one costs a round trip to
PostgreSQL, 80 to 90 µs here. Populating the volume ran at 649 MiB/s.
An independent, uncached reader verified all 32 MiB afterwards.

The same run with the created table altered to store blocks out of line
(`UKDISK_BENCH_STORAGE=extended`, TOAST) gave 3,892 write-through IOPS at
depth 1 (p50 0.220 ms), 27,826 at depth 8, 9,393 first-read IOPS and a
628 MiB/s sequential write, so inline storage was 37% faster for durable
small writes and equal elsewhere. Inside PostgreSQL alone, inserting or
overwriting 16 MiB of random blocks took 165 to 220 ms whichever way the
blocks were stored, and point reads from shared buffers were equal; the
layouts differ in disk use (incompressible data takes 2.0 times its size
inline and 1.4 times out of line) and in page reads per block once the
volume outgrows the server's cache, where inline storage needs the fewest.

### A Linux guest on PostgreSQL volumes

Measured the same day with the native Wasmtime runner (one vCPU, interpreter).
Alpine's 44 MB erofs root image was imported into one volume (84 MB in
PostgreSQL, since erofs data is already compressed) and served read-only;
the 4 GiB sparse data disk template went into a second, writable volume
(144 kB) and carried the overlay root. The local baseline used the same
images as files. Boot time is the guest's uptime when the first scripted
command ran at the shell prompt; the file timings are BusyBox `time` inside
the guest for 64 MiB files in the user's home on the data disk.

| Disk                              | Boot to shell (s) | Write 64 MiB fresh file (s) | `sync` after it (s) | Overwrite with identical bytes, then `sync` (s) |
| --------------------------------- | ----------------: | --------------------------: | ------------------: | ----------------------------------------------: |
| PostgreSQL, provider started cold |              3.13 |                             |                     |                                                 |
| PostgreSQL, provider cache warm   |              2.97 |                       0.042 |               0.493 |                                   0.048 + 0.104 |
| Local files                       |              2.95 |                       0.045 |               0.032 |                                   0.045 + 0.031 |

Booting, and writing into the page cache, cost the same as local files. The
difference is the sync of fresh data: committing 64 MiB of new random rows
is where PostgreSQL spends its time (inserting them with `psql` alone took
413 to 621 ms), with WAL and heap writes of about four times the payload.
An unchanged overwrite skips the row updates. A file written and synced in
one boot had the expected checksum after a second boot from the same volumes.

### A sandbox disk on a remote PostgreSQL over Wi-Fi

Measured December 22, 2026 on a Debian 13 bsdkrun sandbox (4 vCPUs) on the
Ubuntu XPS, with a 20 GiB btrfs dashboard disk whose volume lives in
PostgreSQL 17 on a 2012 Intel MacBook Pro (Core i7-3520M, SATA SSD). The
provider ran on the XPS beside the VM; both machines were on Wi-Fi, 8 ms
apart, and `ssh` streamed 11.6 MiB/s from the XPS to the Mac. Timings are
BusyBox `time` inside the guest for `dd` of 1 GiB followed by `sync`.

| Data written | Time | Rate | Where the time goes |
| --- | ---: | ---: | --- |
| 1 GiB of zeros | 2.7 s | | zero blocks become holes: nothing crosses the network |
| 1 GiB of random bytes | 139 s | 7.4 MiB/s | the Wi-Fi link; the Mac alone inserted 16 MiB of random blocks in 388 ms (durable commit) and 234 ms (asynchronous commit) |

The link is the limit here, not the database: the guest reached about two
thirds of the measured Wi-Fi throughput, the rest being protocol overhead
and the pauses while the provider waits for a commit at its pending limit.

To reproduce, point the example at a database the role can create tables in.
It creates a volume under a random name and drops it on completion.

```sh
cargo run --release --locked -p unkernel-remote-disk --features postgres \
  --example pg-benchmark -- postgres://user:password@127.0.0.1/disks
```

## Cold boot with parallel R2 reads

Measured December 21, 2026 on an Apple M4. A disposable Linux Unkernel guest
copied the 1,116,408-byte BusyBox ELF to an 8 MiB ext4 volume and flushed it
to real Cloudflare R2. Each timed run started a fresh UKDisk provider and a
fresh guest, mounted the volume, and executed `/mnt/busybox true` 21 times.
Each cold run also started with a new, empty provider SSD cache. Three runs
per mode used the same provider binary, volume and network route, alternating
the order. Demand-only runs set `--no-s3-prefetch`.

| Mode | Provider start to first program exit, median (s) | First exec, median (ms) | First exec range (ms) |
| --- | ---: | ---: | ---: |
| Cold, demand reads | 3.770 | 2324.16 | 2254.82–3851.76 |
| Cold, parallel prefetch | 1.627 | 461.94 | 329.56–510.34 |
| Retained SSD cache (one run) | 1.144 | 2.45 | 2.45–2.45 |

Parallel prefetch cut the median time from provider start to first program exit
by 57%. This interval includes connecting to R2, opening the volume,
launching the guest and mounting ext4. The exec-only interval starts at the
guest’s console marker immediately before fork/exec, after some prefetching
has already happened. A retained-cache run follows the three cold pairs.
All executions succeeded and the test removed its R2 objects. The benchmark
program occupied early chunks of this small volume. Workloads reading later
parts of a large volume may see less benefit.

## Executing a program inside Linux from an R2 disk

Measured December 21, 2026 on an Apple M4 with a native Wasmtime Unkernel Linux
guest (one vCPU, JIT enabled) and the UKDisk provider on the same host. The
provider used real Cloudflare R2. The guest mounted an 8 MiB ext4 volume,
copied a 1,116,408-byte static AArch64 BusyBox executable onto it, synced it,
and unmounted it. The provider flushed the journal before subsequent boots.

Each row used a freshly booted guest and executed `/mnt/busybox true` 21
times. The R2 rows also used a newly started provider. The SSD cache was empty
for the first measured boot and retained for the next two. The local baseline
used a local ext4 image with the same executable. All launches exited zero.

| Disk at guest boot | First exec (ms) | Next 20 p50 (ms) | Next 20 p95 (ms) | SSD chunk hits / misses during guest run |
| --- | ---: | ---: | ---: | ---: |
| R2, empty SSD cache | 3838.173 | 0.812 | 1.604 | 0 / 15 |
| R2, retained SSD cache | 2.516 | 0.211 | 0.246 | 15 / 0 |
| R2, retained SSD cache, second restart | 2.124 | 0.205 | 0.227 | 15 / 0 |
| Local raw file, warm host page cache | 2.861 | 0.211 | 0.252 | — |

These are host wall-clock intervals between guest console markers surrounding
fork, exec and wait. They exclude provider startup, guest boot and mounting.
Startup through provider announcement took 0.75 seconds on each retained-cache
run, including checking remote metadata. Separate guest timings put the cold
mount at 539 ms and the two retained-cache mounts below 1 ms. Repeated launches
also benefit from the Linux page cache. The fresh-guest, fresh-provider first
launch isolates the benefit of retaining the clean SSD cache. The SSD file can
also benefit from the host OS page cache across process restarts. This measured
a small executable on one host and route. The disposable R2 objects were removed
after the test.

## Small writes and reads against Cloudflare R2

Measured December 21, 2026 on an Apple M4. The release benchmark called the
Rust backend directly. Each phase issued 32 operations at queue depth one,
accessing 4 KiB in each of 32 distinct 64 KiB chunks in a repeatable shuffled
order. Both R2 modes started with an empty provider cache and a populated
2 MiB volume. The warm pass revisited the same offsets. The local baseline
used a recently written file on the Mac and benefited from the OS page cache.
These timings exclude the guest filesystem and UKDisk network transport.

| Backend | Operation | p50 ms | p95 ms | IOPS |
| --- | --- | ---: | ---: | ---: |
| local file | first read | 0.012 | 0.026 | 50255.4 |
| local file | warm read | 0.011 | 0.018 | 79593.5 |
| local file | write | 0.012 | 0.017 | 75822.2 |
| S3 write-through | first read | 480.881 | 567.817 | 2.0 |
| S3 write-through | warm read | 0.004 | 0.010 | 182123.4 |
| S3 write-through | write | 717.095 | 1337.694 | 1.2 |
| S3 journal | first read | 484.514 | 534.236 | 2.0 |
| S3 journal | warm read | 0.003 | 0.007 | 293917.7 |
| S3 journal | write | 5.099 | 8.942 | 180.5 |

| Backend | Final flush (ms) | Write IOPS including final flush |
| --- | ---: | ---: |
| local file | 9.873 | 3108.3 |
| S3 write-through | 0.000 | 1.2 |
| S3 journal | 5542.866 | 5.6 |

The write-through backend waits for each PUT. The journaled backend acknowledges
a local SQLite commit and uploads in the background. The final flush measures
the remaining time for all 32 writes to reach R2. Each flush figure is a single
observation. A separate, uncached reader checked all 2 MiB, including untouched
bytes. This short run measures burst behavior and cache hits. Sustained throughput
on working sets larger than the cache requires a separate workload.

To reproduce, configure S3 credentials and an endpoint and supply a benchmark
prefix where the account can create, list and delete objects. The example
creates a random child prefix and cleans it up on completion.

```sh
cargo run --release --locked -p unkernel-remote-disk --features s3 \
  --example s3-benchmark -- s3://my-bucket/benchmarks
```

## Cross-worker dashboard attachments

Measured December 19, 2026 from the Ubuntu XPS worker adapter to a disposable 1 GiB sparse disk on the Intel MacBook Pro. The legacy HTTP and binary WebSocket paths went through a temporary gateway on Vultr. The direct path used a binary WebSocket over the workers’ encrypted Tailscale network. All three paths used the same disk and validated the bytes read back.

| Operation | Legacy HTTP | WebSocket via Vultr | WebSocket over Tailscale |
| --- | ---: | ---: | ---: |
| Read 4 KiB | 132.38 ms | 144.14 ms | 4.60 ms |
| Read 128 KiB | 459.41 ms | 595.12 ms | 22.43 ms |
| Write 4 KiB | 124.38 ms | 152.28 ms | 4.85 ms |
| Write 4 KiB and flush | 281.85 ms | 308.20 ms | 16.41 ms |
| Four concurrent 4 KiB reads, whole batch | 584.58 ms | 180.53 ms | 6.86 ms |

Each cell is the upper median of ten timed samples following two warm-ups. Reads targeted a previously written 1 MiB region. These timings include the worker adapter and provider, and exclude guest filesystem overhead.

On this route, a direct 4 KiB read completed about **29× faster** than over legacy HTTP. A 4 KiB write followed by a flush completed **17× faster**. The WebSocket relay completed the batch of four reads **3.2× faster** than legacy HTTP, although every single-operation workload took longer over the relay. Sustained throughput and p95 latency remain unmeasured on this route.

### Production verification

After deployment, the Ubuntu XPS wrote, flushed, and read back test data on disposable disks hosted by the Intel MacBook Pro and Orange Pi. Both the direct connection and the forced gateway relay returned the expected bytes on each host. A Debian VM then read the same data after boot. These checks verified correctness without collecting latency samples.

## Same-host file, TCP, and WebTransport (QUIC) benchmarks

Measured December 14, 2026 on an Apple M4 running macOS 15.6 with Rust 1.100.0 in release mode. The client, bridge and provider used the same host. The table reports the median of three runs for each metric.

| Path | Operation | Block | IOPS | MiB/s | p50 µs | p95 µs | p99 µs |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| local | read | 4 KiB | 782,686 | 3,057.4 | 1.0 | 1.8 | 5.9 |
| local | write | 4 KiB | 467,342 | 1,825.6 | 1.7 | 4.4 | 12.4 |
| local | read | 128 KiB | 82,046 | 10,255.7 | 10.6 | 16.7 | 21.5 |
| local | write | 128 KiB | 114,006 | 14,250.7 | 8.2 | 12.5 | 17.3 |
| local | write+flush | 4 KiB | 209 | 0.8 | 4,962.2 | 5,147.8 | 6,113.4 |
| tcp | read | 4 KiB | 24,384 | 95.2 | 34.0 | 80.4 | 112.3 |
| tcp | write | 4 KiB | 33,906 | 132.4 | 28.2 | 41.3 | 88.3 |
| tcp | read | 128 KiB | 20,601 | 2,575.1 | 46.2 | 63.3 | 109.3 |
| tcp | write | 128 KiB | 19,811 | 2,476.4 | 48.1 | 59.2 | 103.8 |
| tcp | write+flush | 4 KiB | 215 | 0.8 | 4,881.0 | 5,789.9 | 6,450.9 |
| webtransport via bridge | read | 4 KiB | 12,874 | 50.3 | 66.2 | 178.3 | 234.3 |
| webtransport via bridge | write | 4 KiB | 15,937 | 62.3 | 61.1 | 73.5 | 87.1 |
| webtransport via bridge | read | 128 KiB | 2,682 | 335.3 | 367.3 | 394.6 | 546.6 |
| webtransport via bridge | write | 128 KiB | 2,297 | 287.1 | 433.1 | 468.2 | 532.8 |
| webtransport via bridge | write+flush | 4 KiB | 208 | 0.8 | 4,945.0 | 6,022.3 | 7,321.6 |

### Workload

Each run creates a 16 MiB temporary file, fills it and syncs it before measurement. It runs local positional file I/O, then the native TCP client, then the same client through the authenticated WebTransport bridge. The QUIC benchmark pins an ephemeral certificate and includes encryption and both loopback hops. Setup and TLS negotiation finish before sampling.

Each workload has one outstanding operation, with 32 warm-up operations excluded. The benchmark performs 2,000 deterministic random 4 KiB accesses, 512 sequential 128 KiB accesses wrapping over the file, and 128 random 4 KiB write-plus-flush operations per path. Timing uses the caller’s monotonic clock. A write-plus-flush sample includes both calls and both remote round trips. Sequential throughput measures warm host cache and transport performance. Storage-medium reads, WAN round trips, packet loss and guest filesystem overhead need separate measurements.

### Reproduce

From the repository root, run the following command three times. Each invocation prints its own latency distribution. Omit the feature flag to measure just the local and TCP paths.

```sh
cargo run --release -p unkernel-remote-disk --features webtransport --example benchmark
```

The [benchmark source](examples/benchmark.rs) uses the same client and file backend as a native guest attachment.

## Readahead and SSD caches

Measured December 22, 2026 on an Apple M4 (macOS 15.6) against a local
PostgreSQL 18 and a single-node Garage 2.6, both on loopback, one run each.
A freshly opened provider reads 4 KiB at a time sequentially, as a guest
reading a file does: 8 MiB of a PostgreSQL volume and 2 MiB of an S3 volume.

| Backend | No readahead | Readahead | Readahead, filling the SSD cache | From the SSD cache |
| --- | ---: | ---: | ---: | ---: |
| PostgreSQL | 75 MiB/s | 409 MiB/s | 474 MiB/s | 1,046 MiB/s |
| S3 on Garage | 192 MiB/s | 661 MiB/s | 34 MiB/s | 1,265 MiB/s |

Filling the S3 cache awaits a SQLite write of each 64 KiB chunk under its lock,
about 2 ms here and negligible next to a remote bucket's GET. Before the S3
chunk cache moved to WAL with normal syncing, reads from it ran at 112 MiB/s.

The S3 journal acknowledges a 4 KiB write in 0.26 ms (2,570 IOPS), against
6.2 ms (136 IOPS) when each write was a full fsync; a flush after 32 writes
takes 3.4 ms instead of 13 ms. The PostgreSQL backend's 1 MiB sequential reads
reach 2.4 GiB/s with 64-block queries, against 1.5 GiB/s with 32.

### Deployed, over a WAN

Measured December 22, 2026 on the deployed providers: the provider on a
1-vCPU Vultr VM, the database (PostgreSQL 17) on an Intel MacBook Pro over
Tailscale, 51 to 77 ms round trip. A client on the provider's host reads
4 KiB at a time sequentially from regions not read before. The volume is
sparse and these regions are holes, so each fetch carries no payload: the
numbers measure round trips, not bandwidth.

| Provider | Per read | Throughput |
| --- | ---: | ---: |
| Readahead off | 167 ms | 6 IOPS, 0.02 MiB/s |
| Readahead on | 1.22 ms | 822 IOPS, 3.2 MiB/s |
| Readahead on, filling the SSD cache | 1.48 ms | 674 IOPS, 2.6 MiB/s |
| Restarted, from the SSD cache | 0.04 ms | 27,497 IOPS, 107 MiB/s |

Without readahead every read waits for a round trip, one at a time. With it,
the provider asks for up to 8 MiB ahead and a read mostly finds its block in
memory. After a restart, the SSD cache answers without the network.

Reproduce with the cold sequential phases at the end of each example:

```sh
cargo run --release --features postgres --example pg-benchmark -- postgres://user@localhost/db
AWS_ACCESS_KEY_ID=… AWS_SECRET_ACCESS_KEY=… AWS_REGION=garage AWS_ENDPOINT=http://127.0.0.1:3900 AWS_ALLOW_HTTP=true \
  cargo run --release --features s3 --example s3-benchmark -- s3://bucket/benchmarks
```
