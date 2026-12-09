<!--
SPDX-License-Identifier: GPL-2.0-or-later
Copyright (C) 2026 Tsiry Sandratraina
-->

# Unkernel Sandbox SDKs

Create a named sandbox, reuse its saved disk across runs, execute commands, transfer files, and attach a terminal. The SDK and SSH dashboard share the same workspace and limits.

## Get an API key

1. Run `ssh ui@ssh.tsiry-sandratraina.com` with the SSH key you use for your sandboxes.
2. Open the private link and choose **API keys → Generate API key**.
3. Save the key in your application’s secret store or set `UNKERNEL_API_KEY` in your shell. The dashboard displays it once. Use **Revoke** to remove access for that key.

| SDK | Quickstart |
| --- | --- |
| TypeScript (Node.js and Bun) | [Setup and example](typescript/README.md) |
| Python | [Setup and example](python/README.md) |
| Gleam (Erlang target) | [Setup and example](gleam/README.md) |
| Elixir | [Setup and example](elixir/README.md) |

Gleam and Elixir share the [Erlang HTTP and WebSocket client](erlang/src/unkernel_sdk_core.erl).

## Sandbox lifecycle

- **Create** a name once and call create with the same name to reopen it. The default profile is Alpine. Reusing a name with a different requested profile returns HTTP 409.
- **Get** looks up an SDK-created sandbox by name. **List** also returns sandboxes created through SSH or the dashboard. Use their `key` to open an SDK handle.
- **Start** an existing stopped sandbox before opening a terminal or accessing its files. Command and PTY requests wait briefly for the guest service after boot. A stopped sandbox keeps its disk.
- **Delete** removes the instance you selected. Deleting an SDK-created sandbox also deletes its disk and releases its name. SSH-created sandboxes follow the dashboard’s deletion rules.
- **Exec** runs a command with an argument vector. It returns stdout, stderr, exit code, and signal separately. A nonzero exit is a result. Use `sh -c` yourself when you need a shell pipeline. The default wait is 30 seconds and the maximum is 120 seconds.
- **Read and write files** operate on bytes up to 1 MiB per request. Writes replace the target atomically and require its parent directory to exist. Each exec output stream is capped at 1 MiB.

Lifecycle calls use the gateway’s placement and ownership records. Exec and file APIs require a Linux workerd sandbox. Interactive PTY requires a worker with terminal support. Zircon exposes a serial console through SSH.

## Attach your own terminal

Open the sandbox’s `pty` with its initial column and row count. Connect your terminal display to incoming binary frames and send keystrokes as binary frames. Send a text frame containing `{"cols":120,"rows":36}` on resize. Text frames from workerd include `{"type":"ready"}` when guest input is available and an exit or signal event at the end. Each connection opens an independent shell. Closing the connection hangs up that shell. Keep API keys on your server if your terminal frontend runs in a browser.

## HTTP reference

All endpoints below start with `/v1/workspaces/sdk/sandboxes`. Authenticate requests with `Authorization: Bearer $UNKERNEL_API_KEY`. URL-encode names, keys, and file paths.

| Method | Suffix | Payload or response |
| --- | --- | --- |
| GET | (none) | Array of sandbox objects |
| POST | (none) | JSON `{"name":"sdk-demo","os":"alpine"}`, returns sandbox metadata |
| GET | `/by-name/{name}`, `/{key}` | Sandbox metadata including `key`, `instance`, `os`, and `state` |
| POST | `/{key}/start`, `/{key}/stop`, `/{key}/restart` | No body, HTTP 204 |
| DELETE | `/{key}/instances/{instance}` | No body, HTTP 204 |
| POST | `/{key}/exec` | JSON with `command`, optional `args`, `cwd`, `env`, `stdin`, and `timeout_ms` |
| GET, PUT | `/{key}/files?path={path}` | JSON `{"data":"<base64>"}` on GET and in PUT body |
| WS | `/{key}/pty?cols=80&rows=24` | WebSocket with subprotocol `kwtty` |

HTTP 401 means the key is invalid or revoked. HTTP 404 means the resource is unavailable to this key. HTTP 409 can indicate a stopped sandbox or a changed instance. HTTP 501 indicates an unsupported operation on the assigned worker. HTTP 504 indicates a guest command or connection timeout.

## Run the integration check locally

With the patched workerd executable on your PATH and the Alpine build assets in place, run these commands from the repository root.

```sh
cargo build --locked --release -p unkernel-ssh --bin unkernel-gateway
python -m pip install ./native/sdk/python
python test/workerd/sdk.py
```

Build or install the other SDKs using their READMEs, then set `UNKERNEL_TEST_ALL_SDKS=1` to run all four quickstarts through the same local gateway.
