// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Client } from "../dist/index.js";

const client = new Client({ baseUrl: process.env.UNKERNEL_BASE_URL });
const sandbox = await client.create("sdk-demo");
await sandbox.start();

await sandbox.writeFile("/tmp/sdk-demo.txt", Buffer.from("hello from TypeScript\n"));
const result = await sandbox.exec("cat", ["/tmp/sdk-demo.txt"], { timeout_ms: 120_000 });
process.stdout.write(result.stdout);
if (result.exit_code !== 0) throw new Error(result.stderr);
console.log(Buffer.from(await sandbox.readFile("/tmp/sdk-demo.txt")).toString().trim());

const pty = sandbox.pty({ cols: 80, rows: 24 });
await new Promise((resolve, reject) => {
  const deadline = setTimeout(() => pty.terminate(), 130_000);
  pty.on("message", (data, binary) => {
    if (binary) process.stdout.write(data);
    else if (JSON.parse(data.toString()).type === "ready") {
      pty.send(JSON.stringify({ cols: 100, rows: 30 }));
      pty.send(Buffer.from("stty size; exit\r"));
    }
  });
  pty.on("error", reject);
  pty.on("close", code => {
    clearTimeout(deadline);
    if (code === 1000) resolve();
    else reject(new Error("PTY closed with code " + code));
  });
});
await sandbox.stop();
