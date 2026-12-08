// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { spawnSubprocess } from "../core/tty.ts";

export function rexSocket(ctx, host, operation) {
	const [client, socket] = Object.values(new WebSocketPair());
	socket.binaryType = "arraybuffer";
	socket.accept();
	const abort = new AbortController();
	let process, input;
	socket.addEventListener("close", () => {
		abort.abort();
		if (process) ctx.waitUntil(process.close().catch(() => {}));
	});
	socket.addEventListener("message", ({ data }) => {
		if (!input) return;
		const write = typeof data !== "string" ? input.write(new Uint8Array(data)) : data === "eof" && input.close();
		if (write) ctx.waitUntil(write.catch(() => socket.close(1011, "guest input closed")));
	});
	ctx.waitUntil((async () => {
		try {
			process = await spawnSubprocess(host, "/usr/local/bin/rex", ["--timeout", "120s", "__internal",
				operation === "status" ? "autostart-status" : "dial-stdio"], { timeout: 120000, signal: abort.signal });
			input = process.stdin.getWriter();
			socket.send("ready");
			await Promise.all([
				process.stdout.pipeTo(new WritableStream({ write: chunk => socket.send(chunk) })),
				process.stderr.pipeTo(new WritableStream({ write: chunk => socket.send("stderr:" + new TextDecoder().decode(chunk)) }))
			]);
			const end = await process.ended;
			socket.send("exit:" + (end.code ?? 1));
		} catch (error) {
			if (!abort.signal.aborted) socket.send(String(error));
		} finally {
			socket.close(1000);
		}
	})());
	return new Response(null, { status: 101, webSocket: client });
}
