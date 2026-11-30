// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

import { chmodSync, existsSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { randomUUID } from "node:crypto";
import { NetStack } from "../core/net.ts";
import { wispBackend } from "../core/net-wisp.ts";
import { tailscaleFromSpec } from "../core/tailscale/client.ts";
import { directBackend } from "./net.ts";

interface Options {
	tailscaleAuthkey?: string;
	tailscaleState?: string;
	tailscaleLoginServer?: string;
	tailscaleHostname?: string;
	tailscaleAcceptRoutes: boolean;
	tailscaleExitNode?: string;
}

function network(options: Options, wisp: string | readonly string[] | null, mtu: number | null) {
	const path = options.tailscaleState;
	if (path && existsSync(path)) chmodSync(path, 0o600);
	const state = path && existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : undefined;
	const log = (msg: string) => console.error(msg);
	const tunnel = tailscaleFromSpec({
		authKey: options.tailscaleAuthkey ?? process.env.TS_AUTHKEY,
		hostname: options.tailscaleHostname ?? "unkernel",
		controlURL: options.tailscaleLoginServer ?? undefined, acceptRoutes: options.tailscaleAcceptRoutes,
		exitNode: options.tailscaleExitNode ?? undefined, guestAddress: false, state,
	}, { log, onEvent(event) {
		if (event.type === "authurl") log(`[tailscale] to log in, visit ${event.url}`);
		if (event.type === "state" && path) {
			const tmp = `${path}.${randomUUID()}.tmp`;
			try {
				writeFileSync(tmp, JSON.stringify(event.state), { flag: "wx", mode: 0o600 });
				renameSync(tmp, path);
			} catch (e) { log(`[tailscale] saving node state: ${e}`); }
			finally { rmSync(tmp, { force: true }); }
		}
	} });
	const backend = wisp ? wispBackend(wisp, { log }) : directBackend();
	const stack = new NetStack({ backend, tunnel, mtu: mtu ?? undefined, hostLoopback: !wisp, mac: "5a:94:ef:e4:0c:ee", log });
	stack.output = frame => {
		if (process.stdout.writableLength > 1 << 20) return;
		const packet = Buffer.allocUnsafe(frame.length + 4);
		packet.writeUInt32BE(frame.length);
		packet.set(frame, 4);
		process.stdout.write(packet);
	};
	return { stack, close: async () => { stack.close(); backend.close?.(); await tunnel.close(); } };
}

let bridge: ReturnType<typeof network> | undefined;
let pending: Buffer = Buffer.alloc(0);
try {
	for await (const chunk of process.stdin) {
		pending = pending.length ? Buffer.concat([pending, chunk]) : chunk;
		while (pending.length >= 4) {
			const size = pending.readUInt32BE();
			if (size === 0 || size > 65535 + 14) throw new Error("invalid bridge frame length");
			if (pending.length < 4 + size) break;
			const frame = pending.subarray(4, 4 + size);
			pending = pending.subarray(4 + size);
			if (bridge) bridge.stack.send(frame);
			else {
				const { tailnet, wisp, mtu } = JSON.parse(frame.toString());
				bridge = network(tailnet, wisp, mtu);
				process.stdout.write(Buffer.from([1]));
			}
		}
	}
} finally {
	await bridge?.close();
}
