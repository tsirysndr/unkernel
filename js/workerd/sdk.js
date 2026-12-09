// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { execSubprocess } from "../core/tty.ts";

const limit = 1024 * 1024;
const headers = { "x-unkernel-sdk": "1", "cache-control": "no-store" };
const text = (value, max = 4096) => typeof value === "string" && value.length <= max && !value.includes("\0");

function run(box, command, args, options) {
	const { timeout = 30000, signal, ...opts } = options;
	return execSubprocess(box.host, command, args, {
		...opts, timeout, maxBuffer: limit,
		signal: AbortSignal.any([signal, AbortSignal.timeout(timeout)]),
	});
}

export async function sdkOperation(box, request, url) {
	if (box.system !== "linux") return new Response(null, { status: 501, headers });
	try {
		if (url.pathname.endsWith("/exec")) {
			const input = await request.json().catch(() => null);
			const { command, args = [], cwd, env, stdin, timeout_ms = 30000 } = input ?? {};
			if (!command || !text(command) || !Array.isArray(args) || args.length > 128 || !args.every(arg => text(arg)) ||
				(cwd !== undefined && (!cwd || !text(cwd))) ||
				(env !== undefined && (!env || typeof env !== "object" || Array.isArray(env) ||
					Object.entries(env).some(([key, value]) => !key || !text(key, 256) || key.includes("=") || !text(value)))) ||
				(stdin !== undefined && typeof stdin !== "string") ||
				!Number.isInteger(timeout_ms) || timeout_ms < 1 || timeout_ms > 120000) {
				return new Response(null, { status: 400, headers });
			}
			if (stdin && new TextEncoder().encode(stdin).length > limit) return new Response(null, { status: 413, headers });
			if (new TextEncoder().encode(JSON.stringify({ command, args, cwd, env })).length > 28000)
				return new Response(null, { status: 413, headers });
			const result = await run(box, command, args, { cwd, env, input: stdin, timeout: timeout_ms, signal: request.signal });
			return Response.json({ stdout: result.stdout, stderr: result.stderr, exit_code: result.exitCode, signal: result.signal }, { headers });
		}
		const path = url.searchParams.get("path");
		if (!path || !text(path) || /(?:^|\/)(?:\.{1,2})?$/.test(path))
			return new Response(null, { status: 400, headers });
		if (request.method === "GET") {
			const result = await run(box, "/bin/sh", ["-c", 'cat < "$1"', "unkernel-read", path], {
				encoding: "buffer", signal: request.signal,
			});
			if (result.exitCode !== 0) return new Response(null, { status: 404, headers });
			return Response.json({ data: result.stdout.toBase64() }, { headers });
		}
		const input = await request.json().catch(() => null);
		if (typeof input?.data !== "string") return new Response(null, { status: 400, headers });
		if (input.data.length > Math.ceil(limit / 3) * 4) return new Response(null, { status: 413, headers });
		let data;
		try { data = Uint8Array.fromBase64(input.data, { lastChunkHandling: "strict" }); }
		catch { return new Response(null, { status: 400, headers }); }
		if (data.length > limit) return new Response(null, { status: 413, headers });
		// Write in the same directory so publication is an atomic rename.
		const script = [
			'case "$1" in -*) set -- "./$1";; esac',
			'dir=$(dirname -- "$1") || exit',
			'tmp=$(mktemp -- "$dir/.unkernel.XXXXXXXX") || exit',
			'trap \'rm -f -- "$tmp"\' EXIT',
			'cat > "$tmp" && mv -fT -- "$tmp" "$1"',
		].join("\n");
		const result = await run(box, "/bin/sh", ["-c", script, "unkernel-write", path], { input: data, signal: request.signal });
		return new Response(null, { status: result.exitCode === 0 ? 204 : 422, headers });
	} catch (error) {
		const status = error.code === "ENOBUFS" ? 413 :
			["ABORTED", "ETIMEDOUT"].includes(error.code) ? 504 :
			error.code === "EREMOTE" || error instanceof RangeError ? 422 : 502;
		return new Response(null, { status, headers });
	}
}
