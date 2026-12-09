// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { execSubprocess, spawnSubprocess } from "../core/tty.ts";
import { herdrArchive } from "./herdr-archive.js";

const binary = "/usr/local/bin/herdr-core";
const encode = new TextEncoder();
const locate = [
	'if [ -x "$1" ]; then printf "%s" "$1"; exit; fi',
	'p=$HOME/.local/bin/herdr-core',
	'if [ -x "$p" ]; then printf "%s" "$p"; else exit 127; fi',
].join("\n");
const install = [
	'd=$HOME/.local/bin',
	'mkdir -p "$d" || exit',
	'tmp=$(mktemp -d "$d/.herdr-core.XXXXXXXX") || exit',
	"trap 'rm -f -- \"$tmp/herdr-core\" \"$tmp/LICENSE\" \"$tmp/THIRD-PARTY-NOTICES\"; rmdir -- \"$tmp\"' EXIT",
	'tar -xz -C "$tmp" herdr-core LICENSE THIRD-PARTY-NOTICES || exit',
	'chmod 755 "$tmp/herdr-core" || exit',
	'for f in LICENSE THIRD-PARTY-NOTICES; do mv "$tmp/$f" "$d/herdr-core.$f" || exit; done',
	'ln -sfn herdr-core "$d/hc" && mv -f "$tmp/herdr-core" "$d/herdr-core" || exit',
	'printf "%s" "$d/herdr-core"',
].join("\n");

async function packagePath(box, signal) {
	const options = { signal: AbortSignal.any([signal, AbortSignal.timeout(120000)]), timeout: 120000, maxBuffer: 65536 };
	const found = await execSubprocess(box.host, "/bin/sh", ["-c", locate, "herdr-locate", binary], options);
	if (found.exitCode === 0 && found.stdout) return found.stdout;
	if (!herdrArchive) return binary;
	const result = await execSubprocess(box.host, "/bin/sh", ["-c", install, "herdr-setup"], {
		...options, input: Uint8Array.fromBase64(herdrArchive),
	});
	if (!result.stdout || result.exitCode !== 0) throw Error("could not stage the Herdr guest binary");
	return result.stdout;
}

export function herdrSocket(box, url) {
	if (box.system !== "linux") return new Response(null, { status: 501 });
	const op = url.searchParams.get("op");
	const session = url.searchParams.get("session");
	if (session !== null && (op !== "connect" || !/^[a-z0-9][a-z0-9_.-]{0,31}$/.test(session)))
		return new Response(null, { status: 400 });

	let command = binary;
	let args;
	switch (op) {
		case "connect": args = session === null ? ["connect"] : ["connect", "--session", session]; break;
		case "version": args = ["--version"]; break;
		case "platform": command = "uname"; args = ["-sm"]; break;
		case "locate": args = []; break;
		default: return new Response(null, { status: 400 });
	}

	const [client, socket] = Object.values(new WebSocketPair());
	socket.accept();
	socket.binaryType = "arraybuffer";
	const abort = new AbortController();
	let process, pending = Promise.resolve(), queued = 0, eof = false;
	const close = () => {
		abort.abort();
		if (process) box.ctx.waitUntil(process.close().catch(() => {}));
	};
	socket.addEventListener("close", close);
	socket.addEventListener("error", close);
	const opening = (async () => {
		if (op !== "platform") command = await packagePath(box, abort.signal);
		if (op === "locate") {
			args = ["-c", 'if [ -x "$1" ]; then printf "%s\\n" "$1"; else exit 127; fi', "herdr-locate", command];
			command = "/bin/sh";
		}
		return spawnSubprocess(box.host, command, args, { timeout: 120000, signal: abort.signal });
	})();
	const output = stream => new WritableStream({
		write(bytes) {
			const frame = new Uint8Array(bytes.length + 1);
			frame[0] = stream;
			frame.set(bytes, 1);
			socket.send(frame);
		},
	});
	const input = opening.then((child) => child.stdin.getWriter());
	// Both consumers observe the spawn failure, even when the peer sends no input.
	input.catch(() => {});
	socket.addEventListener("message", ({ data }) => {
		const bytes = typeof data === "string" ? data.length : data.byteLength;
		if (eof || (typeof data === "string" && data !== "eof") || queued + bytes > 1024 * 1024) {
			close();
			socket.close(1008, "invalid Herdr input");
			return;
		}
		if (data === "eof") eof = true;
		queued += bytes;
		pending = pending.then(async () => {
			const writer = await input;
			if (data === "eof") await writer.close();
			else await writer.write(new Uint8Array(data));
		}).catch(() => {}).finally(() => { queued -= bytes; });
		box.ctx.waitUntil(pending);
	});
	box.ctx.waitUntil((async () => {
		try {
			process = await opening;
			if (abort.signal.aborted) return;
			await Promise.all([process.stdout.pipeTo(output(0)), process.stderr.pipeTo(output(1))]);
			const result = await process.ended;
			socket.send("exit:" + (result.type === "exit" ? result.code : result.type === "signal" ? 128 + result.signal : 1));
			socket.close(1000);
		} catch (error) {
			if (abort.signal.aborted) return;
			const missing = error.code === "EREMOTE" && error.message.includes("ENOENT");
			const message = missing ? "herdr-core is not installed here\n" : "unkernel: Herdr guest process unavailable\n";
			const stderr = output(1).getWriter();
			await stderr.write(encode.encode(message)).catch(() => {});
			socket.send("exit:" + (missing ? 127 : 1));
			socket.close(1000);
		} finally {
			await process?.close().catch(() => {});
		}
	})());
	return new Response(null, { status: 101, webSocket: client });
}
