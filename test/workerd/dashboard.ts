// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Run with Bun against the temporary worker created by ssh.py.
import assert from "node:assert/strict";

const [origin, id] = process.argv.slice(2);
const headers = { Authorization: "Bearer " + process.env.UNKERNEL_API_TOKEN };
async function term() {
	const url = origin.replace(/^http/, "ws") + "/v1/machines/" + id + "/terminals?rows=24&cols=80";
	const socket = new WebSocket(url, { headers });
	socket.binaryType = "arraybuffer";
	let text = "", closed = false;
	socket.onmessage = e => { if (typeof e.data !== "string") text += new TextDecoder().decode(e.data); };
	socket.onclose = () => { closed = true; };
	async function wait(pattern: RegExp) {
		const until = Date.now() + 90000;
		while (!closed && Date.now() < until) {
			const match = pattern.exec(text);
			if (match) { text = text.slice(match.index + match[0].length); return match; }
			await Bun.sleep(25);
		}
		throw Error("terminal did not return " + pattern);
	}
	await wait(/[#$⇒]/);
	return { socket, wait, send: (cmd: string) => socket.send(new TextEncoder().encode(cmd + "\r")) };
}

const capacity = await fetch(origin + "/v1/ssh-node/resources", { headers });
assert.equal(capacity.status, 200);
const available = await capacity.json();
assert.ok(available.cpus >= 0 && available.memory_bytes >= 0 && available.disk_bytes > 0);
const first = await term(), second = await term();
try {
	first.send("private=first; printf 'TTY-%s\\n' \"$(tty)\"");
	second.send("printf 'TTY-%s VAR-%s\\n' \"$(tty)\" \"${private:-unset}\"");
	const a = await first.wait(/TTY-(\/dev\/pts\/\d+)/);
	const b = await second.wait(/TTY-(\/dev\/pts\/\d+) VAR-unset/);
	assert.notEqual(a[1], b[1]);
} finally {
	first.socket.close();
	second.socket.close();
}

const abort = new AbortController();
try {
	const r = await fetch(origin + "/v1/events?monitor=" + id, { headers, signal: AbortSignal.any([abort.signal, AbortSignal.timeout(90000)]) });
	assert.equal(r.status, 200);
	let stream = "";
	for await (const part of r.body!) {
		stream += new TextDecoder().decode(part);
		const match = /event: monitor\ndata: ([^\n]+)\n\n/.exec(stream);
		if (match) {
			const { lines } = JSON.parse(match[1]);
			assert.ok(lines.some((line: string) => line.startsWith("MEM ")));
			break;
		}
	}
	assert.match(stream, /event: monitor/);
} finally { abort.abort(); }
console.log("PASS: worker resources, independent PTYs and monitor SSE");
