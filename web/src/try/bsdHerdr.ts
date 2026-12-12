// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { KernelHandle } from "../../../js/core/instance.ts";
import { spawnLoginPty } from "../../../js/core/tty.ts";
import bridge from "../../../native/crates/ssh/src/herdr/bridge.pl?raw";
import type { TunnelSocket } from "./tunnel.ts";

async function prepare(vm: KernelHandle, op: string, session: string | null, lifetime: AbortSignal) {
	const signal = AbortSignal.any([lifetime, AbortSignal.timeout(180000)]);
	const pty = await spawnLoginPty(vm.vsock!, { cols: 240, rows: 30, timeout: 180000, signal });
	const close = () => { void pty.close().catch(() => {}); };
	signal.addEventListener("abort", close, { once: true });
	const reader = pty.output.getReader();
	let pending: Uint8Array = new Uint8Array();
	async function read() {
		const { value, done } = await reader.read();
		if (done) throw new Error("BSD Herdr terminal closed");
		const next = new Uint8Array(pending.length + value.length);
		next.set(pending); next.set(value, pending.length);
		pending = next;
	}
	async function until(pattern: RegExp) {
		for (;;) {
			const text = new TextDecoder("latin1").decode(pending);
			const match = pattern.exec(text);
			if (match) {
				pending = pending.subarray(match.index + match[0].length);
				return match[0];
			}
			if (pending.length > 65536) throw new Error("BSD login response exceeded limit");
			await read();
		}
	}
	try {
		signal.throwIfAborted();
		async function prompt() {
			for (;;) {
				const text = new TextDecoder().decode(pending).replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "");
				const match = /(?:login:|[$#%⇒])\s*$/.exec(text);
				if (match) { pending = new Uint8Array(); return match[0]; }
				if (pending.length > 65536) throw new Error("BSD login response exceeded limit");
				await read();
			}
		}
		if ((await prompt()).startsWith("login:")) {
			await pty.write("unkernel\r");
			await prompt();
		}
		// op and session have been validated by the route before reaching the shell.
		await pty.write(`exec /bin/sh -c 'stty raw -echo || exit 1; printf "\\036HC_BOOT\\037"; exec perl - ${op} ${session ?? ""}'\r`);
		await until(/\x1eHC_BOOT\x1f/);
		await pty.write(bridge);
		await until(/\x1eHC_READY\x1f/);
		signal.removeEventListener("abort", close);
		lifetime.addEventListener("abort", close, { once: true });
		return { pty, close, async output(sock: TunnelSocket) {
			for (;;) {
				while (pending.length < 5) await read();
				const header = new DataView(pending.buffer, pending.byteOffset, pending.length);
				const type = pending[0], n = header.getUint32(1);
				if (n > 16384 || type === undefined || type > 2 || (type === 2 && n !== 4)) throw new Error("Invalid BSD Herdr frame");
				while (pending.length < n + 5) await read();
				if (type === 2) {
					sock.send("exit:" + new DataView(pending.buffer, pending.byteOffset + 5, 4).getUint32(0));
					return;
				}
				const frame = pending.slice(4, n + 5);
				frame[0] = type;
				sock.send(frame);
				pending = pending.subarray(n + 5);
			}
		} };
	} catch (error) { close(); throw error; }
}

// hc allows 20 seconds for the first reply. Start the guest's default bridge
// while it boots, so an arriving client can use an already logged-in PTY.
const lifetimes = new WeakMap<KernelHandle, AbortSignal>();
const waiting = new WeakMap<KernelHandle, ReturnType<typeof prepare>[]>();
export function warmHerdr(vm: KernelHandle, lifetime: AbortSignal) {
	if (lifetime.aborted) return;
	lifetimes.set(vm, lifetime);
	let pool = waiting.get(vm);
	if (!pool) { pool = []; waiting.set(vm, pool); }
	// Adding a host and immediately executing a command opens two SSH channels.
	while (pool.length < 2) {
		const opening = prepare(vm, "connect", null, lifetime);
		pool.push(opening);
		void opening.catch(() => {
			const i = pool.indexOf(opening);
			if (i >= 0) pool.splice(i, 1);
		});
	}
	return Promise.all(pool);
}

export function openBsdHerdr(sock: TunnelSocket, kernel: Promise<KernelHandle>, op: string, session: string | null): null {
	const ready = kernel.then(async vm => {
		sock.signal.throwIfAborted();
		const existing = op === "connect" && (session === null || session === "default") && waiting.get(vm)?.shift();
		if (!existing) return prepare(vm, op, session, sock.signal);
		const lifetime = lifetimes.get(vm);
		if (lifetime) warmHerdr(vm, lifetime);
		const connection = await existing;
		sock.signal.addEventListener("abort", connection.close, { once: true });
		if (sock.signal.aborted) connection.close();
		return connection;
	});
	let writing = Promise.resolve(), queued = 0, eof = false;
	sock.onMessage = (data) => {
		if (eof || (typeof data === "string" && data !== "eof")) { sock.close(1008, "invalid Herdr input"); return; }
		const bytes = typeof data === "string" ? new Uint8Array() : data;
		eof = typeof data === "string";
		if ((queued += bytes.length + 4) > 1048576) { sock.close(1009, "guest input buffer full"); return; }
		writing = writing.then(async () => {
			const { pty } = await ready;
			for (let offset = 0; offset < bytes.length || offset === 0; offset += 65536) {
				const chunk = bytes.subarray(offset, offset + 65536);
				const frame = new Uint8Array(4 + chunk.length);
				new DataView(frame.buffer).setUint32(0, chunk.length);
				frame.set(chunk, 4);
				await pty.write(frame);
			}
		}).catch(() => sock.close(1011, "guest input closed")).finally(() => { queued -= bytes.length + 4; });
	};
	void ready.then(async (connection) => {
		try { await connection.output(sock); } finally { connection.close(); }
	}).catch(() => { if (!sock.signal.aborted) sock.send("exit:1"); }).finally(() => sock.close(1000));
	return null;
}
