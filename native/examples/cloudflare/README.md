<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Debian containers on Cloudflare behind the SSH gateway

Three Workers serve the gateway's `basic`, `standard-1` and `standard-2` profiles. Each runs one Debian trixie container per SSH key on the [Cloudflare instance type](https://developers.cloudflare.com/containers/platform/limits/) of the same name.

| SSH username | Worker | vCPU | Memory | Disk |
| --- | --- | --- | --- | --- |
| `basic` | `unkernel-sandbox-basic` | 1/4 | 1 GiB | 4 GB |
| `standard-1` | `unkernel-sandbox-standard-1` | 1/2 | 4 GiB | 8 GB |
| `standard-2` | `unkernel-sandbox-standard-2` | 1 | 6 GiB | 12 GB |

Each Worker implements the gateway's machine API (`/v1/ssh-node`, `/v1/ssh-machines`, terminals, boot logs and port forwards) in [src/index.js](src/index.js). A `Registry` Durable Object holds the worker identity and maps owners to sandboxes. A `Sandbox` Durable Object per owner starts the container and opens each SSH shell as a PTY process. The shell runs as `user`, who has passwordless sudo. `ssh -L` reaches ports on the container's loopback. The containers have outbound internet access. Rex (`rex -S ssh://basic@…`) and the Herdr mobile app connect to the user's Rex server and `herdr-core`, as on the Linux guests.

[image/Dockerfile](image/Dockerfile) builds on `debian:trixie` with the shell setup of the Debian guest image: eza, zoxide, atuin, oh-my-tmux and neofetch at login. It adds ble.sh line editing and the purple `user@sandbox` prompt of the bsdkrun VMs. It installs the coding agents and tools of the guest images, built for x86_64, and Homebrew. Its build context is the repository root, limited to the files listed in `image/Dockerfile.dockerignore`.

## Lifecycle

A sandbox stops 30 minutes after its last SSH session closes, or when the gateway's daily allowance runs out. Before stopping, the Worker backs up `/home` to the R2 bucket `unkernel-sandbox-homes` with `DirectoryBackup` from `@cloudflare/sandbox`, without `~/.cache`. The image carries that package's `sandbox-shim` helper. The next start runs the current image and restores `/home` before the first shell opens. Files in the home directory and Homebrew packages persist across restarts and image updates, but packages installed with `apt` and running programs do not. Each Worker admits `SLOTS` sandboxes, which are set in `wrangler.jsonc`.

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
guest-worker = ["basic=ID", "standard-1=ID", "standard-2=ID"]
```

Connect with `ssh standard-1@ssh.example.com`. Each profile gives the same key its own sandbox.
