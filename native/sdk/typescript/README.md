<!--
SPDX-License-Identifier: GPL-2.0-or-later
Copyright (C) 2026 Tsiry Sandratraina
-->

# TypeScript SDK

Run this SDK in Node.js 22+ or Bun. The package exports TypeScript declarations and an ESM client. Install from this checkout by running `bun install && bun run build` here, then `npm install /path/to/unkernel/native/sdk/typescript` from your application.

Generate a key in **Dashboard → API keys**, then set `UNKERNEL_API_KEY` in your shell. Run `node examples/quickstart.mjs` to create a sandbox, write and read a guest file, run a command, and resize a guest PTY. Set `UNKERNEL_BASE_URL` to point the example at a development gateway.

```ts
import { Client } from "@unkernel/sandbox";

const client = new Client();
const sandbox = await client.create("build-box", { os: "debian" });
await sandbox.start();
const { stdout, stderr, exit_code } = await sandbox.exec("uname", ["-a"]);
console.log({ stdout, stderr, exit_code });
await sandbox.stop();
```

`sandbox.pty({ cols, rows })` returns a [ws WebSocket](https://github.com/websockets/ws). Write binary message data to your terminal renderer, send encoded keystrokes with `socket.send(Buffer.from(text))`, and send resize events as JSON text. Read the [API reference](../README.md) for the control frames and limits.
