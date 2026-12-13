<!-- SPDX-License-Identifier: MIT -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Try Sandbox: the browser side of a tab worker

A Linux sandbox in one browser tab, reachable over SSH while the tab is
open. The page boots unkernel (the Linux kernel compiled to WebAssembly,
with Debian or another distro image) with kwemu's JIT on and two vCPUs by
default when the browser supports SMP and has at least four host threads, shows its
console and then the default user's login shell in a single
[wterm](https://wterm.dev/) terminal, and registers itself with the SSH
gateway as a **tab worker** ([PROTOCOL.md](PROTOCOL.md)): the tab opens one
WebSocket to the gateway and serves the machine API over it, so `ssh
<name>@ssh.example.com`, Rex, Herdr, `ssh -L` forwards and the dashboard's
monitor reach the guest in the tab. It also joins the gateway's sandbox
tailnet with the keys the gateway enrolls it with. Each sandbox has a link
(`?id=<32 hex>`, put into the address bar) that reopens it later with the
same ssh name and its files: the guest's data disk is per link
(`kwdata-try-<first 16 hex>`, in OPFS, or IndexedDB where the page is not
cross-origin isolated), made from the kernel bundle's template on first use.

FreeBSD, NetBSD and OpenBSD Try tabs also register with the gateway. Copy SSH or Copy Herdr to connect to the running BSD guest. FreeBSD also provides Copy Rex. BSD disk changes are saved per sandbox in this browser.

Choose **New branch**, optionally enter a description, then select **Create** to open an independent sandbox in a new tab. The description appears in the branch graph. Linux copies the data disk and resumes running programs from a RAM checkpoint. BSD syncs the filesystem and boots a fresh kernel from a copy of the changed disk blocks. The parent keeps running. **Branches** shows the sandbox family recorded in this browser, including names, creation dates and the current branch. Click a name to open its terminal in another tab. An open sandbox shares its live shell. A closed sandbox boots from its saved filesystem. Use the trash icon beside a branch name to delete its saved disk in this browser. Confirming ends its sessions and keeps its descendants accessible.

Choose **Share** to upload an immutable snapshot. The browser compresses the snapshot with gzip when it reduces the transfer size. The progress bar shows the bytes being transferred. Keep the tab open until the upload finishes, then copy the link. Visitors select **Start my copy** to restore their own sandbox. Files are included by default. Linux can also include running programs and their memory. Links expire after one or seven days. Revoking a link prevents future restores and preserves copies already made. Restoring requires a compatible base image and, for running programs, the same kernel build.

Choose **Cache this distro** to save the selected read-only disk in this browser. Downloads resume after a reload, or manually after pausing. Tabs share saved parts by image version. The cache dialog can remove the current image or its older versions while preserving writable sandbox disks.

A separate React + Vite + TypeScript project: the SDK is imported from
`../../js/core` and `../../js/web` (sources), nothing from `web/`. The few
helpers it shares with the desktop page are copied with a note saying where
from (`src/sandbox/term.ts`, `src/app/store.ts`, parts of `src/sandbox/boot.ts`).

## Layout

- `src/main.tsx` entry; `src/app/config.ts` the URL (`?distro=`, `?id=`,
  `?jit=0`, `?mem=`); `src/sandbox/boot.ts` the boot (kernel download with progress,
  the image over HTTP Range from the CDN, the per-link data disk, Wisp, the
  tailnet node, worker mode where cross-origin isolated else inline);
  `src/app/TryApp.tsx` the page (the bar and the terminal: console while
  booting, then the shell, respawned when it exits); `src/app/style.css`.
- `src/gateway/session.ts` the tab worker: registration and restore, the tunnel, the
  machine, the tailnet enrollment and spec, the view store;
  `src/gateway/registration.ts`, `src/gateway/tunnel.ts` (the mux), `src/gateway/api.ts` (HTTP
  endpoints), `src/gateway/sockets.ts` (terminals, tcp, rex, herdr), `src/monitoring/monitor.ts`
  (SSE samples with `../../crates/api/src/monitor.sh`), `src/gateway/machine.ts`
  (status, logs), `src/sandbox/prompt.ts` (the purple `user@sandbox` prompt and the
  `~/.bashrc` hook).
- `scripts/kernel.ts` the build's inputs as a Vite plugin
  (`virtual:try-kernel`, `dist/guests.json`); `test/` Node tests;
  `public/favicon.svg` the page's own icon; `deploy-page.sh` publishing.

## Build

Environment variables (all read at build time, `scripts/kernel.ts`):

| Variable | Meaning |
| --- | --- |
| `KW_KERNEL=<file>` | the base bundle `unkernel.wasm` (`kernel/build.sh base`); the UP kernel and, if present, the kernel reconstructed from the SMP patch are hashed assets in `dist/assets/` |
| `KW_DISTROS=<dir>` | a directory holding `distros.json` (`guest/tools/distros-json.mjs`): the images' names, sizes, sha256 and image ids; the `.erofs` files need not be there |
| `KW_DISTROS_URL=<url/>` | the CDN the images are on: `<url>distros/<name>-<first 16 hex of sha256>.erofs`; nothing is copied into `dist/` |
| `KW_TRY_ORIGIN=<origin>` | the SSH gateway's origin (default: the page's own) |
| `KW_TRY_DEBIAN_SHA256=<64 hex>` | must equal the debian entry's sha256 (required with `KW_TRY_ORIGIN`: ship the boot-tested image) |
| `KW_WISP=<url>[,<url>]` | the guest's Wisp servers (default `/wisp/` on the page's origin; a path is resolved to `wss://<origin>/path`) |

```sh
pnpm install                       # at the repository root (the workspace has native/try)
cd native/try
KW_KERNEL=../../vendor/build/bundle/unkernel.wasm \
KW_DISTROS=../../vendor/build/distro \
KW_DISTROS_URL=https://pub-1613244910d040329956b67d54060ae7.r2.dev/ \
KW_TRY_ORIGIN=https://ssh.tsiry-sandratraina.com \
KW_TRY_DEBIAN_SHA256=<sha256 of debian.erofs, as distros.json has it> \
pnpm build                         # → dist/ (base /try/)
```

`dist/` holds `index.html`, `assets/` (the kernel `.wasm`, the page's and
the SDK worker's chunks), `favicon.svg` and `guests.json` (each image's CDN
URL, size and hash, for `deploy-page.sh` and the welcome page). Upload the
images to the CDN under `distros/<name>-<sha16>.erofs`; the CDN must allow
CORS `GET` with the `Range` header (and its preflight) from the page's
origin and expose `Content-Range`, `Content-Length`, `Accept-Ranges` and
`ETag` (the SDK validates ranges against the ETag).
For a segmented image, set `"segmented": true` in its distros.json entry and publish contiguous 16 MiB pieces under `<image-url>.parts/0.bin`, `1.bin`, and so on. The final piece contains the remaining bytes. With the original image already in R2, run `uv run --with boto3 python scripts/publish-disk-parts.py --endpoint "$R2_ENDPOINT" --bucket "$R2_BUCKET" "$DISK_KEY"` using the publisher’s AWS profile. R2 copies the ranges within the bucket. Publish all pieces before activating the catalog.
The page caches read-only ranges in the browser's CacheStorage for reuse
after reloads. It caches only content-addressed images and keeps up to
512 MiB of image data across distributions, with HTTP reads on a miss.

`pnpm dev` runs Vite on port 8081 with the same environment (the kernel is
served at `/_kernel/unkernel.wasm`); `pnpm typecheck` runs tsc.

## Deploy

Serve `dist/` at `https://<gateway>/try/` with these headers on every file,
so the page is cross-origin isolated (worker mode, OPFS):

```
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

and long caching on `assets/` (content-hashed names), none on `index.html`
and `guests.json`. `deploy-page.sh [user@host[:port]]` uploads `dist/` to a
release directory on the gateway host, checks the CDN serves each image's
range to the page's origin, and switches the live symlink Caddy serves.
The gateway serves `/wisp/` (the guest's network) and `/v1/workspaces/try`
on the same origin.

## Test

```sh
pnpm test        # node --test: the tunnel mux and machine API against a fake gateway and a fake kernel handle
pnpm typecheck
```

The tests drive `src/gateway/tunnel.ts`, `src/gateway/api.ts`, `src/gateway/sockets.ts`,
`src/gateway/machine.ts`, `src/monitoring/monitor.ts`, `src/sandbox/prompt.ts` and
`src/gateway/registration.ts` with a fake WebSocket as the gateway and a fake
kernel handle; `test/raw-loader.mjs` makes Node accept the `?raw` import of
`monitor.sh`. The page itself is tested by hand: open
`https://<gateway>/try/`, wait for the shell, run the ssh command the bar
shows from another machine, reload the page (same name and files), open the
link in a new tab while the first is open (the bar says the sandbox is still
open), close both and open the link again.

## URL

`/try/?distro=<name>&id=<link>`: `distro` one of the build's images (debian
by default), `id` a sandbox link (filled in by the page). `?jit=0` turns
kwemu's JIT off, `?mem=<MiB>` sets the memory, and `?cpus=<N>` chooses
the vCPU count up to the available host threads and kernel limit.
`?cpus=1` uses the single-CPU kernel. `?worker=0` keeps the kernel on the
page's thread with one CPU.
