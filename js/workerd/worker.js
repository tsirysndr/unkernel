// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export { Sandbox } from "./sandbox.js";

const failure = (status, error) => Response.json({ error }, { status });
const randomId = () => crypto.randomUUID().replaceAll("-", "");

export default {
	fetch(request, env) {
		if (!env.TOKEN || request.headers.get("Authorization") !== "Bearer " + env.TOKEN)
			return failure(401, "worker authentication required");
		return env.REGISTRY.get(env.REGISTRY.idFromName("node")).fetch(request);
	}
};

export class Registry {
	constructor(ctx, env) {
		this.sql = ctx.storage.sql;
		this.env = env;
		this.memoryMiB = Number(env.MEMORY_MIB);
		this.slots = Number(env.SLOTS);
		if (!Number.isSafeInteger(this.memoryMiB) || this.memoryMiB <= 0 ||
			!Number.isSafeInteger(this.slots) || this.slots <= 0) throw new Error("invalid worker capacity");
		this.sql.exec("CREATE TABLE IF NOT EXISTS node (slot INTEGER PRIMARY KEY, id TEXT NOT NULL)");
		this.sql.exec("INSERT OR IGNORE INTO node VALUES (1, ?)", randomId());
		this.sql.exec("CREATE TABLE IF NOT EXISTS machines (owner TEXT PRIMARY KEY, id TEXT UNIQUE NOT NULL)");
	}
	sandbox(id) {
		return this.env.SANDBOX.get(this.env.SANDBOX.idFromName(id));
	}
	async fetch(request) {
		const path = new URL(request.url).pathname;
		const { method } = request;
		const [{ id: node }] = this.sql.exec("SELECT id FROM node WHERE slot = 1");
		const expected = request.headers.get("x-unkernel-node");
		if (expected && expected !== node) return failure(409, "worker identity changed");
		if (request.headers.has("x-unkernel-instance")) return failure(409, "branches unavailable");
		const usage = /^\/v1\/ssh-machines\/([a-f0-9]{64})$/.exec(path);
		if (path === "/v1/ssh-node" && method === "GET")
			return Response.json({ id: node, keys: Array.from(this.sql.exec("SELECT owner FROM machines"), row => row.owner), relocation: 0 });
		if ((path === "/v1/ssh-node" && method === "POST") || (usage && method === "PUT")) {
			const spec = await request.json().catch(() => null);
			if (!spec) return failure(400, "missing machine configuration");
			if (spec.guest !== "alpine" || spec.cpus !== 1 || spec.memory_mib !== this.memoryMiB || spec.network)
				return failure(422, `requires offline Alpine with one CPU and ${this.memoryMiB} MiB`);
			if (!Number.isInteger(spec.daily_seconds) || spec.daily_seconds < 1 || spec.daily_seconds > 86400)
				return failure(422, "invalid daily running time");
			const existing = usage && this.sql.exec("SELECT id FROM machines WHERE owner = ?", usage[1]).toArray()[0];
			if (!existing && this.sql.exec("SELECT count(*) AS n FROM machines").one().n >= this.slots)
				return failure(429, "worker capacity reached");
			if (!usage) return Response.json(node);
			const id = existing?.id ?? randomId();
			if (!existing) this.sql.exec("INSERT INTO machines VALUES (?, ?)", usage[1], id);
			const started = await this.sandbox(id).fetch("http://sandbox/claim?seconds=" + spec.daily_seconds);
			return started.ok ? Response.json({ id }) : started;
		}
		if (usage && method === "GET") {
			const [machine] = this.sql.exec("SELECT id FROM machines WHERE owner = ?", usage[1]);
			if (!machine) return failure(404, "unknown owner");
			const status = await this.sandbox(machine.id).fetch("http://sandbox/status");
			return Response.json({ ...machine, ...await status.json() });
		}
		const terminal = /^\/v1\/machines\/([a-f0-9]{32})\/(terminals|logs)$/.exec(path);
		if (terminal && method === "GET" && this.sql.exec("SELECT id FROM machines WHERE id = ?", terminal[1]).toArray().length) {
			return this.sandbox(terminal[1]).fetch(request);
		}
		return failure(404, "unknown worker endpoint");
	}
}
