// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Exercise the browser's WebSocket protocol against a running test guest.
import assert from "node:assert/strict";
import { once } from "node:events";
import { setTimeout as delay } from "node:timers/promises";

const url = new URL(process.argv[2] + "/terminals?cols=80&rows=24");
url.protocol = "ws:";
const bearer = Buffer.from(process.env.UNKERNEL_API_TOKEN).toString("base64url");

async function shell() {
  const socket = new WebSocket(url, ["kwtty", "bearer." + bearer]);
  socket.binaryType = "arraybuffer";
  let output = "";
  socket.onmessage = ({ data }) => {
    output += typeof data === "string" ? data : Buffer.from(data).toString();
  };
  async function until(pattern) {
    for (let i = 0; i < 200; i++) {
      const match = output.match(pattern);
      if (match) return match;
      await delay(50);
    }
    throw Error("Missing guest output " + pattern + ": " + output.slice(-200));
  }
  await once(socket, "open");
  await until(/# /);
  return {
    socket, until,
    send: command => socket.send(new TextEncoder().encode(command + "\n")),
    output: () => output,
  };
}

const denied = new WebSocket(url, ["kwtty", "bearer.invalid"]);
await once(denied, "error");
const a = await shell();
const b = await shell();
try {
  a.send('v=first; echo "FIRST_$$"');
  const first = (await a.until(/FIRST_(\d+)/))[1];
  b.send('echo "SECOND_${v:-empty}_$$"');
  const second = (await b.until(/SECOND_empty_(\d+)/))[1];
  assert.notEqual(first, second);
  assert.doesNotMatch(a.output(), /SECOND_empty_/);
  const closed = once(b.socket, "close");
  b.socket.close();
  await closed;
  a.send('echo "SURVIVED_${v}_$$"');
  await a.until(new RegExp("SURVIVED_first_" + first));
  a.send('while kill -0 ' + second + ' 2>/dev/null; do sleep 1; done; echo HUNG_"UP"');
  await a.until(/HUNG_UP/);
} finally {
  a.socket.close();
  b.socket.close();
}
