<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Unkernel sandbox cluster architecture

One SSH key identifies a user's workspace across SSH, Rex, and the browser dashboard. The coordinator records where each sandbox lives. Shared workers can run Wasmtime and workerd while individual sandboxes move between them.

```mermaid
flowchart LR
    SSH["SSH and Rex clients"] -->|"SSH key authentication"| GW
    Browser["Browser dashboard"] -->|"HTTPS, live updates over SSE,<br/>terminal over WebSocket"| GW

    subgraph Control["Gateway and coordinator"]
        GW["Unkernel gateway"]
        Coord["Placement coordinator"]
        DB[("Gateway SQLite<br/>owners, routes, and workspace sessions")]
        GW --> Coord
        Coord <--> DB
    end

    subgraph Runtime["Shared workers"]
        Native["Authenticated Wasmtime API<br/>Rust host and Wasm kernel"]
        Raw[("Native guest disks")]
        Native <--> Raw

        Edge["Authenticated workerd API"]
        Registry["Registry Durable Object<br/>worker identity and sandbox inventory"]
        Sandbox["Sandbox Durable Object<br/>Wasm kernel in V8"]
        Overlay[("Durable Object SQLite<br/>changed disk blocks and sandbox state")]
        Images["Read-only kernel and guest images"]
        Store[("S3-compatible object storage<br/>optional cluster recovery")]

        Edge --> Registry
        Registry --> Sandbox
        Images --> Sandbox
        Sandbox <--> Overlay
        Overlay -.->|"Cluster storage when configured"| Store
    end

    GW -->|"Authenticated private HTTP and WebSocket"| Native
    GW -->|"Authenticated private HTTP and WebSocket"| Edge
    GW <-->|"Outbound SSH tunnel opened by the worker"| BYOC["Owner-only BYOC worker<br/>Rust agent and local runtime"]

    ControlPlane["Headscale enrollment"]
    GW -->|"Authorize enrollment for the sandbox owner"| ControlPlane
    ControlPlane -.->|"Private network identity"| Sandbox
    ControlPlane -.->|"Private network identity"| Native
```

- **Connect.** SSH and Rex use the SSH key at the gateway. Running `ssh ui@ssh.tsiry-sandratraina.com` issues a single-use link for the browser dashboard. Dashboard requests resolve the same owner before the gateway forwards them to the worker.
- **Store.** Gateway SQLite records ownership and placement. Guest files live on worker disks. Workerd starts from a read-only base and stores changed blocks in the sandbox's Durable Object. A compatible workerd cluster can recover committed state from object storage when configured for it.
- **Migrate.** A cold transfer stops and fences the Wasmtime source, stages changed blocks against the destination base image, and imports them into workerd. The gateway switches the route after validating the destination. See [Cold disk transfers](README.md#cold-disk-transfers).
- **Share.** On a supported shared workerd worker, the publisher creates a stopped disk checkpoint and gets an unlisted link. The recipient redeems it in their own SSH workspace. The fork boots from its own writable disk under the recipient's identity. Revoking the link removes the shared checkpoint and preserves copies that already exist.
