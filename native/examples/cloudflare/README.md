<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Linux containers on Cloudflare behind the SSH gateway

Three Workers serve the gateway's container profiles, one Worker per [Cloudflare instance type](https://developers.cloudflare.com/containers/platform/limits/). Each SSH key gets one container per profile. The SSH username picks the distribution and the instance type.

| Worker | vCPU | Memory | Disk | Debian trixie | Gentoo | Fedora | Slackware | NixOS |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `unkernel-sandbox-basic` | 1/4 | 1 GiB | 4 GB | `basic` | `gentoo-basic` | `fedora-basic` | `slackware-basic` | `nixos-basic` |
| `unkernel-sandbox-standard-1` | 1/2 | 4 GiB | 8 GB | `standard-1` | `gentoo-1` | `fedora-1` | `slackware-1` | `nixos-1` |
| `unkernel-sandbox-standard-2` | 1 | 6 GiB | 12 GB | `standard-2` | `gentoo-2` | `fedora-2` | `slackware-2` | `nixos-2` |

Each Worker implements the gateway's machine API (`/v1/ssh-node`, `/v1/ssh-machines`, terminals, boot logs and port forwards) in Gleam, compiled to JavaScript: [src/unkernel_sandbox](src/unkernel_sandbox) holds the logic, on typed bindings for the Workers platform in [src/cloudflare](src/cloudflare), and [src/worker.mjs](src/worker.mjs) exports the handler and the Durable Object classes. `wrangler deploy` runs `gleam build --target javascript` first, and `gleam test --target javascript` runs the unit tests. A `Registry` Durable Object holds the worker identity and maps owners to sandboxes. A `Sandbox` Durable Object per owner starts the container and opens each SSH shell as a PTY process. The shell runs as `user`, who has passwordless sudo. `ssh -L` reaches ports on the container's loopback. The containers have outbound internet access. Rex (`rex -S ssh://fedora-1@…`) and the Herdr mobile app connect to the user's Rex server and `herdr-core`, as on the Linux guests.

[image/Dockerfile](image/Dockerfile) builds the Debian image on `debian:trixie` with the shell setup of the Debian guest image: eza, zoxide, atuin, oh-my-tmux and neofetch at login. It adds ble.sh line editing and the purple `user@sandbox` prompt of the bsdkrun VMs. It installs the coding agents and tools of the guest images, built for x86_64, and Homebrew. Its build context is the repository root, limited to the files listed in `image/Dockerfile.dockerignore`.

The Gentoo, Fedora, Slackware and NixOS images start from the bsdkrun VM images with the same tools ([bsdkrun images](../bsdkrun/images)). Build Gentoo, Fedora and Slackware with `build.sh`. Build NixOS with `build-nixos.sh`, then import its root with `docker import`. [image/distro.Dockerfile](image/distro.Dockerfile) then adds the sandbox user, ble.sh, the prompt, `sandbox-shim`, a static socat for port forwards and the README through [image/setup-user.sh](image/setup-user.sh). Pass the image as `BASE` and the distribution's name and install command as `NAME` and `PKG`. Each Worker names the images in `wrangler.jsonc`: `sandbox` for Debian, and `gentoo`, `fedora`, `slackware` and `nixos`.

## Sandbox network

Once a container is ready, the Worker joins it to the owner's sandbox tailnet. It starts `tailscaled`, using a TUN device when the VM has one and userspace networking otherwise. It then requests a short-lived key from the gateway host's HTTPS enrollment endpoint ([enroll-http.py](../sandbox-tailnet/enroll-http.py)) and runs `tailscale up` against the public Headscale control URL. The endpoint authenticates the Worker by the machine API token the gateway stores for it, then runs the same checks as the SSH enrollment helper. The node identity lives in `/home/.tailscale`, so a sandbox keeps its tailnet name and address across restarts. The machine status reports them as `network`.

## Lifecycle

A sandbox stops 30 minutes after its last SSH session closes, or when the gateway's daily allowance runs out. Before stopping, the Worker backs up `/home` to the R2 bucket `unkernel-sandbox-homes` with `DirectoryBackup` from `@cloudflare/sandbox`, without `~/.cache`. The image carries that package's `sandbox-shim` helper. The next start runs the current image and restores `/home` before the first shell opens. Files in the home directory and Homebrew packages persist across restarts and image updates, but packages installed with `apt` and running programs do not. Each Worker admits `SLOTS` sandboxes, which are set in `wrangler.jsonc`. An image larger than its instance type's disk runs with the same vCPU and memory and a larger disk: Gentoo, Slackware and NixOS exceed the 4 GB of `basic`.

A sandbox saved as a whole-container snapshot before these backups existed starts from that snapshot once. It switches to a `/home` backup at its next stop. If a backup fails, the Worker keeps a whole-container snapshot instead, so the files are not lost.

## Deploy

The three Workers run one image, pinned by digest in `wrangler.jsonc`. To change it, build `image/Dockerfile` on an x86_64 Docker host from the repository root, then push it to the account's registry. The default registry credentials last 15 minutes, which is too short for a slow uplink, so log in with longer ones. Replace the digest in `wrangler.jsonc` with the pushed one.

```sh
docker build -f native/examples/cloudflare/image/Dockerfile -t registry.cloudflare.com/ACCOUNT/unkernel-sandbox:TAG .
npx wrangler containers registries credentials registry.cloudflare.com --push --expiration-minutes 240 --json
docker login registry.cloudflare.com -u USERNAME --password-stdin
docker push registry.cloudflare.com/ACCOUNT/unkernel-sandbox:TAG
```

A first deploy can report that the container settings were not fully applied, or that the migration tag failed a precondition. Run the same deploy again. Generate one API token per Worker and keep it.

The Worker is written in Gleam, so the machine that deploys needs [Gleam](https://gleam.run) installed: `wrangler deploy` runs `gleam build --target javascript` first.

```sh
cd native/examples/cloudflare
npm install
npx wrangler r2 bucket create unkernel-sandbox-homes
for env in basic standard-1 standard-2; do
    openssl rand -hex 32 > "token-$env"
    npx wrangler deploy --env "$env"
    npx wrangler secret put TOKEN --env "$env" < "token-$env"
done
```

On the coordinator, register each Worker with the gateway configuration that owns the placement database. Pin its profile to the printed worker identity, and enable `guest-username` on the gateway that accepts public SSH.

```sh
export UNKERNEL_API_TOKEN=...   # the primary machine API token
for env in basic standard-1 standard-2; do
    UNKERNEL_WORKER_TOKEN="$(cat token-$env)" unkernel-gateway join --config gateway.toml \
        "https://unkernel-sandbox-$env.ACCOUNT.workers.dev/"
    curl -fsS -H "Authorization: Bearer $(cat token-$env)" \
        "https://unkernel-sandbox-$env.ACCOUNT.workers.dev/v1/ssh-node" | jq -r .id
done
```

```toml
guest-username = true
guest-worker = ["basic=BASIC_ID", "gentoo-basic=BASIC_ID", "fedora-basic=BASIC_ID",
    "slackware-basic=BASIC_ID", "nixos-basic=BASIC_ID", "standard-1=STANDARD1_ID", "gentoo-1=STANDARD1_ID", ...]
```

Connect with `ssh standard-1@ssh.example.com` or `ssh nixos-basic@ssh.example.com`. Each profile gives the same key its own sandbox.
