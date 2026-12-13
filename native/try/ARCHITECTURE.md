<!-- SPDX-License-Identifier: MIT -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Try sandbox architecture

A Try sandbox runs its kernel and guest programs in the browser tab that opened it. The SSH gateway gives that tab a stable sandbox name and routes remote connections to it. Closing the hosting tab ends the running guest. Reopening its link in the same browser can boot it again with its saved files.

## How a remote terminal reaches the guest

```mermaid
flowchart LR
    client["SSH, Rex, Herdr or dashboard"] --> gateway["SSH gateway"]
    subgraph tab["Hosting browser tab"]
        session["Tab worker session"]
        ui["React UI and wterm"]
        runtime["Kernel SDK"]
        guest["Linux or BSD guest"]
        ui <-->|"console or PTY"| runtime
        session <-->|"machine API and streams"| runtime
        runtime <--> guest
    end
    session -->|"HTTPS registration"| gateway
    session <-->|"tab-initiated WebSocket tunnel"| gateway
    cdn["Image CDN"] -->|"read-only disk ranges or parts"| runtime
    runtime <-->|"writable disk state"| disk[("Browser storage")]
    runtime <-->|"guest network traffic"| wisp["Wisp proxy"]
```

The browser terminal connects directly to the kernel SDK. A remote SSH terminal takes a longer path. The gateway accepts the SSH connection, looks up the sandbox, and opens a terminal stream through the tab's existing WebSocket. The tab connects that stream to the guest and relays input, output and resize events. The same tunnel carries machine status, TCP forwards and monitor samples. Guest outbound traffic uses Wisp. Tailnet enrollment also provides private connectivity between eligible sandboxes. [Gateway session](src/gateway/session.ts) · [Stream handlers](src/gateway/sockets.ts) · [Wire protocol](PROTOCOL.md)

## From page load to shell

1. The entry point reads the URL and selects a Linux sandbox, BSD console, branch view or shared snapshot. The page renders a terminal before boot so it can display progress. [Entry point](src/main.tsx)
2. The tab registers with `POST /v1/workspaces/try`. On success the session records the returned link in the address bar, opens the tunnel, and begins tailnet enrollment. The link identifies which local disk to open. The tunnel ticket authenticates the connection and a separate bearer token authorizes machine requests. [Registration](src/gateway/registration.ts) · [Tunnel](src/gateway/tunnel.ts)
3. On Linux, kernel loading can overlap registration. The boot path obtains the disk identity before attaching the writable disk. The terminal shows kernel output and then opens a login shell on a PTY when guest userspace is ready. BSD selects its kernel and disk from `guests.json` and wires the terminal directly to the guest console. A connected tunnel and a usable shell are separate milestones. [Linux boot](src/sandbox/boot.ts) · [Linux terminal](src/app/TryApp.tsx) · [BSD console](src/app/BsdTryApp.tsx)

## What survives closing the tab

| State | Where it lives | What happens on reopen |
| --- | --- | --- |
| Base distro image | Immutable CDN object, with read-only ranges or parts cached in the browser | Tabs using the same image version can reuse cached bytes. |
| Linux filesystem changes | A per-link data disk in OPFS in worker mode, or IndexedDB in inline mode when available | The kernel mounts the saved disk over the base distro. |
| BSD filesystem changes | A per-sandbox, per-OS overlay of changed disk blocks | BSD boots its base disk with the saved changes applied. |
| Running processes and terminal | Memory in the hosting tab | An ordinary reopen starts a fresh kernel. An explicitly captured Linux RAM checkpoint can resume programs. |

The image cache and writable guest disks have separate lifetimes. Removing cached image parts frees space and allows those parts to be fetched again. Deleting a branch removes its saved disk. [Image cache](src/images/ImageCache.tsx) · [Branch deletion](src/branches/delete-branch.ts)

## Viewing, branching and sharing

- **Open an existing branch.** If its hosting tab is alive, a second tab can mirror the terminal and send input through a browser channel. If the host has closed, the branch view can boot from the saved filesystem. [Branch view](src/branches/BranchView.tsx)
- **Create a branch.** The parent opens a new tab and transfers a checkpoint to that window. The child registers its own sandbox and seeds its own writable disk. Linux can resume the captured RAM and terminal. BSD syncs its filesystem and boots a new kernel from the copied disk changes. [Checkpoint and restore](src/branches/branch.ts)
- **Share a snapshot.** The hosting tab uploads the disk changes and, optionally on Linux, RAM. Opening the share link lets the recipient start an independent copy against a compatible base image. This also works after the original tab closes, while the share is valid. [Share UI](src/branches/Share.tsx) · [Share service](shares/)
