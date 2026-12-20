<!-- SPDX-License-Identifier: MIT -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Try Sandbox: the browser side of a tab worker

A Linux sandbox in one browser tab, reachable over SSH while the tab is
open. The page boots unkernel (the Linux kernel compiled to WebAssembly,
with Debian or another distro image) with kwemu's JIT on and two vCPUs by
default when the browser supports SMP and has at least four host threads, shows its
console and then the default user's login shell in a single
[wterm](https://wterm.dev/ghostty) terminal powered by libghostty, and registers itself with the SSH
gateway as a **tab worker** ([PROTOCOL.md](PROTOCOL.md)): the tab opens one
WebSocket to the gateway and serves the machine API over it, so `ssh
<name>@ssh.example.com`, Rex, Herdr, `ssh -L` forwards and the dashboard's
monitor reach the guest in the tab. It also joins the gateway's sandbox
tailnet with the keys the gateway enrolls it with. Each sandbox has a link
(`?id=<32 hex>`, put into the address bar) that reopens it later with the
same ssh name and its files: the guest's data disk is per link
(`kwdata-try-<first 16 hex>`, in OPFS, or IndexedDB where the page is not
cross-origin isolated), made from the kernel bundle's template on first use.

To size a new sandbox, open the chevron beside **+**, select **Customize resources…**, and choose the OS, vCPUs, memory in MiB, and writable disk size in GiB. BSD disks start at their published image size and grow in 0.5 GiB increments up to 64 GiB. On growth, Try checks a temporary copy of the resized root filesystem before saving it. FreeBSD defaults to one vCPU and loads its SMP kernel when you select more. Select the **Edit sandbox resources** CPU icon beside the chevron to change a running sandbox. Applying a change syncs its files and restarts that sandbox with the same disk and link. Existing disks can grow. **+** opens another terminal on the current sandbox.

The [Chrome and Firefox extensions](../browser-extension/README.md) open a public repository from a supported Git host in a fresh NixOS (root `flake.nix`) or Debian sandbox. The default action clones the repository to disk. The extension’s **⋮ → Mount** option uses ArtifactFS. Both open the shell at `~/repos/<repo>`. Use **Recent repositories** in the tab strip to filter saved workspaces by repository, sandbox name or Git branch at last open. Select a workspace to resume its sandbox, or choose **Open fresh** for a separate checkout.

Repository sandboxes start Bash with Neofetch, zoxide and Atuin disabled. Run `source /etc/unkernel-extras.bash` to enable all three for the current shell. Debian repository shells also use plain `ls` until you source the extras file to enable `ls='eza -l'`. Debian and NixOS reuse their usual cached disk images.

**Snapshot** saves one local restore point per sandbox. Restoring it keeps the sandbox link and replaces later changes. Linux resumes saved programs and files. BSD boots from the saved filesystem.

The terminal strip keeps the original sandbox pinned. Select **+** to open an independent login shell in the active sandbox, sharing its files and processes. Use the chevron to boot another sandbox from the published OS catalog. Switching tabs keeps their sessions running. Closing the last tab of an added sandbox ends that sandbox. The browser address bar belongs to the original sandbox. On Linux, select the stars beside the palette and choose a coding tool to launch it in its own terminal in the current sandbox. Open the palette on the right to search the bundled Ghostty themes, preview their colors, or return to Unkernel. Under **Fonts**, select a monospace or Nerd Font and preview its letters and symbols. Adjust **Font size** from 10 to 32 pixels to resize the terminal grid. Theme and font selections apply across terminals and persist in this browser.

FreeBSD, NetBSD and OpenBSD Try tabs also register with the gateway. Copy SSH or Copy Herdr to connect to the running BSD guest. FreeBSD also provides Copy Rex. BSD disk changes are saved per sandbox in this browser.

Choose **New branch**, optionally enter a description, then select **Create** to open an independent sandbox in a new tab. The description appears in the branch graph. Linux copies the data disk and resumes running programs from a RAM checkpoint. BSD syncs the filesystem and boots a fresh kernel from a copy of the changed disk blocks. The parent keeps running. **Branches** shows the sandbox family recorded in this browser, including names, creation dates and the current branch. Click a name to open its terminal in another tab. An open sandbox shares its live shell. A closed sandbox boots from its saved filesystem. Use the trash icon beside a branch name to delete its saved disk in this browser. Confirming ends its sessions and keeps its descendants accessible.

Choose **Share** to upload an immutable snapshot. The browser compresses the snapshot with gzip when it reduces the transfer size. The progress bar shows the bytes being transferred. Keep the tab open until the upload finishes, then copy the link. Visitors select **Start my copy** to restore their own sandbox. Files are included by default. Linux can also include running programs and their memory. Links expire after one or seven days. Revoking a link prevents future restores and preserves copies already made. Restoring requires a compatible base image and, for running programs, the same kernel build.

On boot, Try downloads missing read-only disk parts in the background, one at a time, while the sandbox starts. Automatic downloads respect Data Saver and leave at least 256 MiB of browser quota available. Open the cache button to see progress, pause, or resume manually. Pausing or removing an image disables automatic downloads for that image version. While caching is active, boot reads move needed parts ahead of the background queue. Tabs share each in-progress part download. Debian, Debian services, and Debian web environments also reuse byte-identical ranges from sibling images cached in the same browser. Reopening an image converts eligible older full copies to references. Removing an image keeps any bytes another cached image still needs. The cache dialog can remove the current image or its older versions while preserving writable sandbox disks.

A separate React + Vite + TypeScript project: the SDK is imported from
`../../js/core` and `../../js/web` (sources), nothing from `web/`. The few
helpers it shares with the desktop page are copied with a note saying where
from (`src/sandbox/term.ts`, `src/app/store.ts`, parts of `src/sandbox/boot.ts`).

## Terminal keyboard shortcuts

Press **Ctrl+Shift+Space** (**⌘K** on Mac) in a terminal, release the keys, then press an action below. For example, follow the combination with **T** for a new terminal in the current sandbox. On Mac, the prefix waits silently for 2.5 seconds. Press **H** after **⌘K** for help, or **Esc** to cancel the sequence. You can also click the **⌘** button to open shortcut help or use the action keys directly on a focused tab-bar button.

| Key | Action |
| --- | --- |
| H | Show keyboard shortcuts |
| T | Open another terminal in the current sandbox |
| ← / → | Switch to the previous or next terminal tab |
| O | Choose an operating system for a new sandbox |
| A | Choose an AI coding tool on a supported Linux guest |
| S | Open terminal settings |
| M | Open the active sandbox’s monitor |
| B / G | Create a branch / open the branch graph |
| L / C | Open sharing / open the image cache |
| Y / R / D | Copy the SSH command / Rex address / Herdr host |
| F | Open port forwarding |

Shell and monitor shortcuts become available with their corresponding buttons. In a focused tab strip, Left, Right, Home, and End also navigate the tabs.

## Layout

See the [architecture diagram](ARCHITECTURE.md) for the boot sequence, remote terminal path and storage lifetimes.

- `src/main.tsx` reads the URL and starts the sandbox or branch view.
- `src/app/` contains the Linux and BSD page components, URL configuration,
  shared view store, port-forwarding dialog and page styles.
- `src/sandbox/` boots the kernel and sets up the terminal, shell prompt and BSD Herdr connection.
- `src/gateway/` manages the tab's session, registration, tunnel and machine API,
  including terminal and TCP streams.
- `src/branches/` handles snapshots, disk copying, branch history, sharing
  and communication between tabs.
- `src/monitoring/` contains the monitor dialog and samples served over SSE.
- `src/images/` contains the image cache controls and their stylesheet.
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
cd native/try
bun install                       # bun manages native/try (its own bun.lock, outside the root's pnpm workspace)
KW_KERNEL=../../vendor/build/bundle/unkernel.wasm \
KW_DISTROS=../../vendor/build/distro \
KW_DISTROS_URL=https://pub-1613244910d040329956b67d54060ae7.r2.dev/ \
KW_TRY_ORIGIN=https://ssh.tsiry-sandratraina.com \
KW_TRY_DEBIAN_SHA256=<sha256 of debian.erofs, as distros.json has it> \
bun run build                         # → dist/ (base /try/)
```

`dist/` holds `index.html`, `assets/` (the kernel `.wasm`, the page's and
the SDK worker's chunks), `favicon.svg` and `guests.json` (each image's CDN
URL, size and hash, for `deploy-page.sh` and the welcome page). Upload the
images to the CDN under `distros/<name>-<sha16>.erofs`; the CDN must allow
CORS `GET` with the `Range` header (and its preflight) from the page's
origin and expose `Content-Range`, `Content-Length`, `Accept-Ranges` and
`ETag` (the SDK validates ranges against the ETag).
For a segmented image, set `"segmented": true` in its distros.json entry and publish contiguous 16 MiB pieces under `<image-url>.parts/0.bin`, `1.bin`, and so on. The final piece contains the remaining bytes. With the original image already in R2, run `uv run --with boto3 python scripts/publish-disk-parts.py --endpoint "$R2_ENDPOINT" --bucket "$R2_BUCKET" "$DISK_KEY"` using the publisher’s AWS profile. R2 copies the ranges within the bucket. Publish all pieces before activating the catalog. When releasing a Debian variant, run `python3 scripts/shared-disk-layout.py /path/to/debian-<hash>.erofs /path/to/debian-services-<hash>.erofs /path/to/debian-dev-<hash>.erofs > src/images/debian-layouts.json` from `native/try`. The tool verifies the image digests and compares the bytes before recording reusable ranges. Unknown image revisions use the normal segmented downloader.
The page caches read-only ranges in the browser's CacheStorage for reuse
after reloads. It caches only content-addressed images and keeps up to
512 MiB of image data across distributions, with HTTP reads on a miss.

`bun run dev` runs Vite on port 8081 with the same environment (the kernel is
served at `/_kernel/unkernel.wasm`); `bun run typecheck` runs tsc.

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
bun run test        # node --test: the tunnel mux and machine API against a fake gateway and a fake kernel handle
bun run typecheck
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

## Debian services

Choose **Services** in a Debian Try sandbox, select a service and version, and
click **Start**. Try opens a Debian tab for that service and version. First-start
downloads and startup messages stream to its terminal. The version picker includes published Linux ARM64 image tags.
Refresh the bundled list with `node native/try/scripts/refresh-service-tags.mjs` before building Try.
Docker services then follow
container logs. Press **Ctrl+C** to open the shell and leave the service running.
Click **+** in the service tab to open another shell in the same Debian sandbox
while logs continue streaming. The shell reaches the service on its loopback port.
A green dot beside the endpoint in **Services** indicates a ready service. Use **Restart** to restart the service in the same sandbox, or **Stop** to shut it down. Starting the same version from the same parent reuses its sandbox.
**Stop here** controls older services installed in the parent. From another
distro, **Services** opens a Debian sandbox.
Installation runs on first use. The panel streams guest output and checks that
a listener is reachable before showing **Running**. Use **Refresh status** to
check a slow startup and **Logs** for container output.

Connect from the Debian shell on the displayed loopback port. To use a desktop
client, open **Forward port** and forward that port over SSH. The supplied
configurations are for local development. Versions sharing a port must be
stopped before another can bind it. A stopped container keeps its filesystem
and volumes; selecting another version creates a separate container. SpiceDB’s
in-memory datastore lasts only for the running process.

PostgreSQL 17, 18 and 19 can run as Debian packages. Select an `-alpine`
version to run PostgreSQL in Docker. MariaDB and Redis also offer a Debian
package option. Container services download the selected ARM64 image on
first start. New Debian sandboxes store Docker layers on the persistent
ext4 data disk using overlay2. Sandboxes with existing containers, images
or volumes keep their current Docker store.
Large images need sufficient guest disk and RAM. TigerBeetle requires a kernel
with io_uring. The DuckDB service runs a Quack server on guest loopback port 9494 and
keeps its database at `~/service.duckdb`. Click **+** and run
`duckdb-2.0.1 -connect` in the same sandbox to query it. Service tabs boot the regular Debian disk and mount a shared read-only tools layer with pgcli, mycli, litecli, DuckDB, its Quack and HTTPFS extensions, Prisma Studio and Drizzle Gateway. New service sandboxes run both studios as ordinary Debian processes with the bundled Node and Bun runtimes. Existing container-backed studios keep their saved connections and databases. Cached Debian parts work in both regular and service tabs. On the build host, assemble the ARM64 studio tools with `scripts/build-studios.sh studios.tar.gz`. Rebuild the service image from the published Debian EROFS with
`scripts/build-service-image.sh BASE.erofs debian-services.erofs studios.tar.gz`. Publish the hashed
image and segments, then update `src/services/debian-image.json` before deploying.
Opening `/try/?distro=debian&services=clients` provisions the same tools
together in a standalone Debian sandbox.

### Mount a local folder

In a Linux Try tab in Chrome or Edge, click the outline folder icon and choose a directory on your computer. The dialog shows its path under `/mnt/host/`. Folders open read-only. Select **Allow edits** before choosing the folder to let guest writes change local files. The browser exposes file modification times for reading. Timestamps set with `touch` are visible to the guest for the lifetime of the mount. Use **Unmount** to disconnect it. Unmount local folders before saving or sharing a snapshot with running programs.

To hide host files or keep build output on the sandbox disk, create `.unkernelignore` in the folder you select:

```gitignore
# Hide matches from the guest, including direct reads and writes.
.env
*.log
private/

# Give the guest its own writable dependency and build directories.
:local /node_modules/
:local /target/
```

Ignore patterns follow Git ignore syntax, including `!` exceptions. A plain `node_modules/` hides every directory with that name. A `:local` rule takes a literal path relative to the mount root, starting with `/`. For a nested redirect such as `:local /packages/web/node_modules/`, the parent directory must exist and be visible. An explicit redirect takes precedence over an ignore pattern at the same path.

The guest sees each redirect as a symlink into its own persistent home directory. It starts empty on first use, even if the host directory already contains files. Redirects work on read-only mounts. Their contents survive remounts in the same sandbox and are keyed by the mount folder name and redirect path. Edit the rules on your computer and remount to apply changes.

For S3-compatible storage, choose **Garage S3** in Services and start it. In its terminal, run `source /etc/garage-s3.env`. The single-node service provisions the `sandbox` bucket at `http://127.0.0.1:3900` and keeps objects and credentials when restarted. Use Forward port for access from your computer.

### Development environments

Open **Development environments** in the terminal tab strip. Laravel, Symfony, Ruby on Rails, and Cloudflare workerd open a Debian sandbox with the framework, dependencies, SQLite, and an editable starter under `~/projects`. First boot prepares SQLite and application secrets for the frameworks that use them. The workerd starter includes the Cloudflare CLI (`cf --help`) and serves HTML at `/` and JSON at `/api` from `worker.js`. Use **Preview app** to inspect the server response, read logs, or control the server. Forward port 8000 for a browser with full JavaScript, CSS, and asset loading. Inside the project, `sandbox-dev status`, `sandbox-dev restart`, and `sandbox-dev logs` control the same process.

The **Nix** environment boots NixOS with Devbox, devenv, and Flox already in the registered Nix store. Run `devbox version`, `devenv --version`, or `flox --version` to inspect the installed tools. New project dependencies can still require network access.

The web starters share one immutable Debian development image. Workerd adds its own read-only Cloudflare CLI layer. New Nix environments use the regular NixOS disk with a separate tools layer. The browser caches each immutable disk independently. Each sandbox keeps its own writable disk, and existing checkpoints retain their original disk layout. To rebuild, run `environments/build-image.sh SOURCE.erofs debian-dev.erofs` (or `nixos-dev.erofs`) as root in a disposable Linux container with erofs-utils, curl and dpkg. Debian requires an arm64 builder. The NixOS build also needs Nix with support for local stores. Publish with `environments/publish-image.sh` and put its verified image metadata into `environments/images.json` before building the page.

For services and the Nix environment, run `scripts/build-profile-layer.sh BASE.erofs FULL_PROFILE.erofs TOOLS.erofs` as root on Linux with erofsfuse, erofs-utils, rsync and Python. The builder verifies the merged filesystem against the full profile. Use `environments/build-cf-layer.sh TOOLS.erofs` for the workerd layer with npm and erofs-utils. Publish each tools disk under a content-hashed filename with its 16 MiB segments, then record the filename, size and matching base SHA-256 in `environments/layers.json`.

For a language project, choose PHP, Ruby, Erlang/OTP, Elixir, Gleam, Go, Zig, Rust, Python, Clojure CLI, Deno, Bun, or Node.js in **Development environments**, then select a published version. Try downloads the toolchain on first use and keeps it on that sandbox’s writable disk. **Runtime version** switches the same project to another available version. Run `mise current` in the project to inspect its pin or `mise exec -- COMMAND` to run a command with it. PHP, Ruby, Go, Zig, Deno, Node.js, Bun, Clojure, Erlang/OTP, Elixir and Gleam projects install their selected releases directly with mise on Debian. PHP uses checksum-pinned ARM64 CLI archives from the official Debian PHP images. Ruby uses mise’s precompiled ARM64 releases. The Rust environment uses prebuilt Nix packages. Python projects use uv-managed interpreters and a per-version virtual environment, so `uv run python --version` reflects the selection.

Choose **Java JDK** after the Clojure CLI version, or **Erlang/OTP** after the Gleam or Elixir version. **Runtime version** lets you switch either version in the open project. Both pins are recorded in `mise.toml`. Clojure offers Temurin 17, 21 (default), and 25. Gleam offers OTP 27 (default) and 28. Elixir offers OTP versions with a matching prebuilt Elixir release.

### Database browsers

Choose **Prisma Studio** or **Drizzle Gateway** from Services. Inside a PostgreSQL, MySQL or MariaDB service tab, you can also select a database browser under **Manage in this sandbox** and start it alongside the database. Both tools use a login scoped to the local `sandbox` database. First start seeds three community projects and six related tasks in `demo_projects` and `demo_tasks`. Later starts preserve changes. Standalone Prisma Studio uses SQLite. Standalone Drizzle Gateway starts PostgreSQL in its sandbox. The menu stays available during installation.

* **Prisma Studio** starts with a persistent SQLite file in a standalone service tab. For PostgreSQL or MySQL, enter its connection URL in the service modal. A database in the same sandbox is reachable at `127.0.0.1`. Restart Studio after changing the URL. Use **Forward port** with 5555 on both ends and open `http://localhost:5555`.
* **Drizzle Gateway** uses port 4983. Read the generated password with `cat /etc/drizzle-gateway.pass` in the service terminal, then sign in through the forwarded port. When started alongside a database in the same sandbox, use `127.0.0.1` and its database port. To add the database manually, paste the **Database connection URL** from the Services modal into Drizzle Gateway.
