<!-- SPDX-License-Identifier: GPL-2.0-or-later -->
<!-- Copyright (C) 2026 Tsiry Sandratraina -->
# Tab workers: a browser-hosted guest behind the SSH gateway

A browser tab that runs the Debian unkernel registers with the gateway as a
**tab worker**. The gateway cannot connect to a browser, so the tab opens one
WebSocket to the gateway (the tunnel) and serves the machine API over it; the
gateway exposes the tab as a loopback HTTP endpoint, as it does for BYOC private
workers, so placement, claims, terminals, port forwards, Rex, Herdr and the
dashboard monitor need no changes.

## Registration

`POST /v1/workspaces/try` (no auth; rate limited per IP) → `201`:

```json
{ "slot": "tab-<32 hex>", "name": "amber-otter-42", "owner": "<64 hex>",
  "ticket": "<64 hex>", "token": "<64 hex>", "instance": "<64 hex>",
  "link": "<32 hex>",
  "ssh": "ssh amber-otter-42@ssh.example.com",
  "tunnel": "wss://ssh.example.com/v1/workspaces/try/tab-<hex>/tunnel",
  "tailnet": { "server": "https://ssh.example.com", "controlPublicKey": "mkey:<64 hex>" } }
```

- `name` is unique among live tabs: `<adjective>-<animal>-<2 digits>`.
- `owner` is the SSH owner key the gateway uses in `/v1/ssh-machines/{owner}`;
  `instance` is the machine ID the tab reports.
- `token` is the bearer token the gateway sends on every API call; the tab
  checks it.
- The ticket expires if no tunnel opens within 2 minutes.
- Each IP can make a burst of 30 new sandboxes, with one registration
  replenished per minute. Restoring a known link and waiting for it to close consume no creation quota. A rate-limited response is `429` with a
  `Retry-After` header in seconds. The gateway accepts up to 20 tabs at once.
- `link` identifies the sandbox for later restores. The gateway stores only
  its hash, bound to `name`, `owner` and `instance`; a link unused for 90 days
  expires. Names held by a link are never handed to a fresh registration.

### Restore

`POST /v1/workspaces/try` with the JSON body `{ "restore": "<32 hex>" }`
registers a new tab (new slot, ticket and token) that keeps the link's `name`,
`owner` and `instance`, and returns the same `link`; the browser keeps the
disk, the link keeps the identity. While a tab with that name is still
registered (pending, live or in its grace period) the answer is `409`
`{ "error": "that sandbox is still open" }`. An unknown link is answered like
a fresh registration, with a new link. Clients sending `Prefer: sandbox-status` receive
`200 {"state":"busy"}` for an occupied link and can wait before retrying. An empty body is a fresh registration;
a malformed one is `400`.

## Tunnel

`GET /v1/workspaces/try/{slot}/tunnel?ticket=…` upgrades to a WebSocket. One
tunnel per slot; a second connection replaces the first. When the tunnel closes
an explicit `1000` close with reason `tab closing` releases the slot on the next cleanup pass. Other disconnects get a 60 s grace period (the name is freed, the loopback
port closed, the Headscale node pruned).

Control frames are JSON text; payload frames are binary with a 4-byte
big-endian stream id prefix. Stream ids are chosen by the gateway, odd for
HTTP requests and even for WebSockets; they are never reused within a tunnel.

### HTTP requests (gateway → tab)

```json
{ "type": "request", "id": 1, "method": "PUT", "path": "/v1/ssh-machines/<owner>",
  "headers": { "authorization": "Bearer <token>", "content-type": "application/json" } }
```

followed by zero or more binary payload frames (the request body) and
`{ "type": "end", "id": 1 }`. The tab answers:

```json
{ "type": "response", "id": 1, "status": 200, "headers": { "content-type": "application/json" } }
```

followed by binary payload frames (the response body, streamed; the monitor's
`text/event-stream` and the boot log use several) and `{ "type": "end", "id": 1 }`.
Either side may send `{ "type": "abort", "id": 1 }` to drop a stream.

### WebSockets (gateway → tab)

```json
{ "type": "open", "id": 2, "path": "/v1/machines/<instance>/terminals?rows=24&cols=80",
  "headers": { "authorization": "Bearer <token>" } }
```

The tab answers `{ "type": "opened", "id": 2 }`, or a `response` + `end` with
a non-101 status to refuse. Afterwards both sides send text frames as
`{ "type": "text", "id": 2, "data": "…" }` and binary frames as binary payload
frames; `{ "type": "close", "id": 2, "code": 1000, "reason": "" }` closes.

### Keepalive

The gateway sends `{ "type": "ping" }` every 30 s; the tab answers
`{ "type": "pong" }`. Three missed pongs close the tunnel.

## What the tab serves

The endpoints of `js/workerd/worker.js` and `sandbox.js` for one machine:
`GET /v1/ssh-node`, `POST /v1/ssh-node`, `GET /v1/ssh-node/resources`,
`PUT|GET /v1/ssh-machines/{owner}`, `GET /v1/machines/{id}[/logs]`,
WebSockets `/terminals`, `/tcp/{port}`, `/rex/{status|dial}`, `/herdr`,
`POST /v1/machines/{id}/{start|stop|restart}` (no-ops: the tab is the
lifecycle), `GET /v1/events?monitor={id}` (SSE, `monitor.sh` samples), and
`POST /v1/machines/{id}/herder` (501).

## SSH

`ssh <name>@ssh.example.com` with any key reaches the tab's guest: the
gateway resolves the name to its slot and uses `http://127.0.0.1:{port}` with
the tab's token. Rex (`rex -S ssh://<name>@…`), Herdr, `ssh -L` forwards and
the dashboard monitor work as for any worker.

## Tailnet

The tab joins the sandbox tailnet with the browser Tailscale client:
`POST /v1/sandbox-enroll/{owner}/{instance}` with `Authorization: Bearer
<token>` returns `{server, hostname, machineKey, nodeKey, authKey}` once the
gateway sees the tab's machine running; `controlPublicKey` comes from the
registration since Headscale's `/key` has no CORS. Try sends a separate
`X-Unkernel-Browser-Network` credential on enrollment. Tabs on the same origin
and browser profile share this random secret in IndexedDB. The controller
groups their nodes under one Headscale user. Each machine has its own keys, SSH
name and disk. While two machines are online, either can ping the other's SSH
username as a short DNS name. A sandbox link does not carry the network credential.

`DELETE /v1/sandbox-enroll/{owner}/{instance}` with the same bearer token
removes the instance's controller identity and the node(s) of the owner's
Headscale user named after the tab. The gateway sends it itself when a closed
tab's grace period ends, before it deletes the tab's row; a restored sandbox
enrolls again and gets fresh node keys.
