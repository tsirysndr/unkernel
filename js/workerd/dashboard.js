// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { connectGuest, connectMonitor, connectRex, execSubprocess, spawnLoginPty, spawnPty } from "../core/tty.ts";

const encode = new TextEncoder();
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

export function guestSocket(box, url, port, rex) {
	const [client, socket] = Object.values(new WebSocketPair());
	socket.accept();
	socket.binaryType = "arraybuffer";
	const abort = new AbortController();
	let session, writer, queued = 0, input = Promise.resolve();
	const close = () => {
		abort.abort();
		if (session) box.ctx.waitUntil(session.close().catch(() => {}));
	};
	socket.addEventListener("close", close);
	socket.addEventListener("error", close);
	const size = (value, fallback) => Math.min(1000, Math.max(1, Number(value) || fallback));
	// Wait for the guest service while the upgrade itself completes immediately.
	const raw = port || rex;
	const sdk = !raw && url.searchParams.get("mode") === "sdk";
	const opening = (async () => {
		const opts = { timeout: raw ? 10000 : 120000, signal: abort.signal };
		const dimensions = { ...opts, cols: size(url.searchParams.get("cols"), 80), rows: size(url.searchParams.get("rows"), 24) };
		if (rex) session = await connectRex(box.host, rex === "dial", opts);
		else if (port) session = await connectGuest(box.host, port, opts);
		else if (box.system === "linux") session = await spawnPty(box.host, undefined, [], dimensions);
		else session = await spawnLoginPty(box.host, dimensions);
		if (abort.signal.aborted) { await session.close(); throw Error("connection closed"); }
		if (raw) {
			writer = session.writable.getWriter();
			socket.send("ready");
		} else if (sdk) socket.send(JSON.stringify({ type: "ready" }));
	})();
	socket.addEventListener("message", ({ data }) => {
		const bytes = typeof data === "string" ? data.length * 2 : data.byteLength;
		if (queued + bytes > 1024 * 1024) {
			close();
			socket.close(1009, "guest input buffer full");
			return;
		}
		queued += bytes;
		input = input.then(async () => {
			await opening;
			if (typeof data !== "string") {
				if (raw) await writer.write(new Uint8Array(data));
				else await session.write(new Uint8Array(data));
			} else if (raw && data === "eof") await writer.close();
			else if (!raw) {
				const { cols, rows } = JSON.parse(data);
				if (Number.isInteger(cols) && Number.isInteger(rows)) session.resize(size(cols, 80), size(rows, 24));
			}
		}).catch(() => socket.close(1011, "guest input closed")).finally(() => { queued -= bytes; });
		box.ctx.waitUntil(input);
	});
	box.ctx.waitUntil((async () => {
		try {
			await opening;
			const output = raw ? session.readable : session.output;
			let received = false;
			await output.pipeTo(new WritableStream({ write: bytes => { received = true; socket.send(bytes); } }));
			if (rex) { socket.send(rex === "dial" || received ? "exit:0" : "exit:1"); socket.close(1000); }
			else if (port) socket.send("eof");
			else {
				if (sdk) {
					const end = await session.ended;
					socket.send(JSON.stringify(end));
				}
				socket.close(1000);
			}
		} catch (error) {
			if (!abort.signal.aborted) {
				// Older BSD helpers tell the SSH gateway to retry Rex through a login PTY.
				if (raw) socket.send(String(error.message ?? error).slice(0, 512));
				socket.close(1011, "guest connection unavailable");
			}
		}
	})());
	return new Response(null, { status: 101, webSocket: client });
}

export async function setupHerder(box) {
	const helper = new Uint8Array(box.env.HERDER_HELPER);
	const digest = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", helper)), b => b.toString(16).padStart(2, "0")).join("");
	const { stdout } = await execSubprocess(box.host, "/bin/sh", ["-c", box.env.HERDER_SETUP, "herder-setup", digest], {
		input: helper, signal: AbortSignal.timeout(130000), maxBuffer: 32768
	});
	return Response.json(JSON.parse(stdout.replace(/^SEND_HELPER\n/, "")), { headers: { "Cache-Control": "no-store" } });
}

// BSD's kwforward exposes a login terminal. Send the sampler in short,
// acknowledged lines so canonical input queues cannot truncate the script.
async function loginShell(box, signal) {
	const pty = await spawnLoginPty(box.host, { rows: 30, cols: 240, timeout: 60000, signal });
	const reader = pty.output.getReader();
	const decoder = new TextDecoder();
	let buffer = "";
	const close = () => { void pty.close().catch(() => {}); };
	signal.addEventListener("abort", close, { once: true });
	if (signal.aborted) close();
	void pty.ended.finally(() => signal.removeEventListener("abort", close)).catch(() => {});
	async function waitFor(pattern) {
		for (;;) {
			const match = pattern.exec(buffer);
			if (match) {
				buffer = buffer.slice(match.index + match[0].length);
				return match;
			}
			const { done, value } = await reader.read();
			if (done || buffer.length > 1024 * 1024) throw Error("guest monitor shell closed");
			buffer += decoder.decode(value, { stream: true }).replace(/\r/g, "").replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "");
		}
	}
	try {
		let prompt = await waitFor(/(?:login:|[$#%⇒])\s*$/);
		if (prompt[0].startsWith("login:")) {
			await pty.write((box.system === "xnu" ? "mac" : "unkernel") + "\r");
			await waitFor(/[$#%⇒]\s*$/);
		}
		return { pty, close, waitFor };
	} catch (error) {
		close();
		throw error;
	}
}

// BSD workers expose a login PTY. Acknowledge each chunk so the terminal's
// input queue cannot drop bytes before the privileged helper receives them.
export async function bsdVolumeHook(box, script, disk, fs, operation) {
	if (!/^[a-f0-9]{64}$/.test(disk) || !["ffs","zfs","ufs"].includes(fs) || !["mount","release"].includes(operation))
		throw Error("Invalid managed volume request");
	const { pty, close, waitFor } = await loginShell(box, AbortSignal.timeout(120000));
	try {
		const encoded = Array.from(new TextEncoder().encode(script), byte => "\\0" + byte.toString(8).padStart(3, "0")).join("");
		await pty.write(`exec /bin/sh -c 'stty -echo; echo UKVOL_READY; data=; while IFS= read -r line && [ -n "$line" ]; do data=$data$line; echo UKVOL_NEXT; done; runner=; if [ "$(id -u)" != 0 ]; then if command -v sudo >/dev/null; then runner="sudo -n"; else runner="doas -n"; fi; fi; printf "%b" "$data" | $runner /bin/sh -s -- ${disk} ${fs} ${operation}; echo UKVOL_EXIT_$?'\r`);
		await waitFor(/(?:^|\n)UKVOL_READY\n/);
		for (let i = 0; i < encoded.length; i += 224) {
			await pty.write(encoded.slice(i, i+224) + "\r");
			await waitFor(/(?:^|\n)UKVOL_NEXT\n/);
		}
		await pty.write("\r");
		const result = await waitFor(/(?:^|\n)UKVOL_EXIT_(\d+)\n/);
		if (result[1] !== "0") throw Error("BSD managed volume hook exited " + result[1]);
	} finally { close(); }
}

export async function syncGuest(box) {
	// The Starnix boot image has no persistent writable disk.
	if (box.system === "zircon") return true;
	if (box.system === "linux") {
		const sync = box.kernel.requestSync();
		// Older kernels only issue the sync IRQ's flush for mounted filesystems.
		// An attached raw disk also needs to acknowledge the host's barrier.
		for (const disk of box.extraDisks ?? []) await disk.flush();
		if (!await sync) return false;
		for (const disk of box.extraDisks ?? []) await disk.flush();
		return true;
	}
	// The BSD kernels do not service the Linux host-sync IRQ.
	const login = await loginShell(box, AbortSignal.timeout(30000));
	try {
		await login.pty.write("sync && echo UKSYNC_''DONE\r");
		await login.waitFor(/(?:^|\n)UKSYNC_DONE\n/);
		await box.rootDisk.flush();
		for (const disk of box.extraDisks ?? []) await disk.flush();
		return true;
	} finally {
		login.close();
	}
}

async function bsdMonitor(box, signal) {
	const { pty, close, waitFor } = await loginShell(box, signal);
	try {
		await pty.write(`exec /bin/sh -c 'stty -echo; echo UKMON_SCRIPT; s=; while IFS= read -r l && [ -n "$l" ]; do s=$s$l; echo UKMON_NEXT; done; exec /bin/sh -c "$(printf "%b" "$s")"'\r`);
		await waitFor(/(?:^|\n)UKMON_SCRIPT\n/);
		const script = box.env.MONITOR.replaceAll("\\", "\\\\").replaceAll("\n", "\\n");
		for (let i = 0; i < script.length; i += 224) {
			await pty.write(script.slice(i, i + 224) + "\r");
			await waitFor(/(?:^|\n)UKMON_NEXT\n/);
		}
		await pty.write("\r");
		await waitFor(/(?:^|\n)UKMON_READY\n/);
		return { close, async sample() {
			await pty.write("sample\r");
			return (await waitFor(/(?:^|\n)UKMON_BEGIN\n([\s\S]*?)UKMON_END\n/))[1];
		} };
	} catch (error) {
		close();
		throw error;
	}
}

export function monitor(box) {
	const abort = new AbortController();
	let next = 0, shell, shellAbort;
	const stream = new ReadableStream({
		start(controller) { controller.enqueue(encode.encode(": connected\n\n")); },
		async pull(controller) {
			if (next > Date.now()) await delay(next - Date.now());
			if (abort.signal.aborted) return;
			let data, sample;
			try {
				if (box.system === "linux") {
					const { stdout } = await execSubprocess(box.host, "/bin/sh", ["-c", box.env.MONITOR], {
						input: "sample\n", signal: AbortSignal.any([abort.signal, AbortSignal.timeout(60000)]), maxBuffer: 1024 * 1024
					});
					sample = /UKMON_BEGIN\n([\s\S]*?)UKMON_END\n/.exec(stdout)?.[1];
				} else if (box.system === "zircon") {
					const signal = AbortSignal.any([abort.signal, AbortSignal.timeout(60000)]);
					const conn = await connectMonitor(box.host, { signal });
					const close = () => { void conn.close().catch(() => {}); };
					signal.addEventListener("abort", close, { once: true });
					try {
						let stdout = "";
						const decoder = new TextDecoder();
						for await (const chunk of conn.readable) {
							stdout += decoder.decode(chunk, { stream: true });
							if (stdout.length > 1024 * 1024) throw Error("oversized monitor sample");
						}
						sample = /UKMON_BEGIN\n([\s\S]*?)UKMON_END\n/.exec(stdout)?.[1];
					} finally {
						signal.removeEventListener("abort", close);
						close();
					}
				} else {
					shellAbort ??= new AbortController();
					const deadline = setTimeout(() => shellAbort.abort(), 60000);
					try {
						shell ??= await bsdMonitor(box, AbortSignal.any([abort.signal, shellAbort.signal]));
						sample = await shell.sample();
					} finally {
						clearTimeout(deadline);
					}
				}
				if (!sample) throw Error("incomplete sample");
				data = { lines: sample.trimEnd().split("\n"), time: Date.now() };
			} catch {
				shellAbort?.abort();
				shellAbort = undefined;
				shell?.close();
				shell = undefined;
				data = { error: "Waiting for guest monitor." };
			}
			if (!abort.signal.aborted) controller.enqueue(encode.encode("event: monitor\ndata: " + JSON.stringify(data) + "\n\n"));
			next = Date.now() + 2500;
		},
		cancel() { abort.abort(); }
	});
	return new Response(stream, { headers: { "Content-Type": "text/event-stream", "Cache-Control": "no-store" } });
}
