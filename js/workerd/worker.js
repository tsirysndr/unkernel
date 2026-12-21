// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { restoreMachine } from "./cold-import.js";
import { checkpoint } from "./shares.js";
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
		this.checkpointOperations = new Set();
		this.machineActions = new Map();
		this.sql.exec("CREATE TABLE IF NOT EXISTS checkpoints (id TEXT PRIMARY KEY, disk TEXT NOT NULL, guest TEXT NOT NULL, ready INTEGER NOT NULL)");
		this.memoryMiB = Number(env.MEMORY_MIB);
		this.slots = Number(env.SLOTS);
		this.cpus = Number(env.CPUS);
		if (!Number.isInteger(this.cpus) || this.cpus < 1 || this.cpus > 64 || (this.cpus > 1 && typeof env.CPU?.startSandboxCpu !== "function"))
			throw new Error("SMP requires the custom workerd CPU binding");
		if (!Number.isSafeInteger(this.memoryMiB) || this.memoryMiB <= 0 ||
			!Number.isSafeInteger(this.slots) || this.slots <= 0) throw new Error("invalid worker capacity");
		this.sql.exec("CREATE TABLE IF NOT EXISTS node (slot INTEGER PRIMARY KEY, id TEXT NOT NULL)");
		this.sql.exec("INSERT OR IGNORE INTO node VALUES (1, ?)", randomId());
		this.sql.exec("CREATE TABLE IF NOT EXISTS machines (owner TEXT PRIMARY KEY, id TEXT UNIQUE NOT NULL)");
		const columns = this.sql.exec("PRAGMA table_info(machines)").toArray();
		if (!columns.some(col => col.name === "import_hash")) {
			this.sql.exec("ALTER TABLE machines ADD COLUMN import_hash TEXT");
			this.sql.exec("ALTER TABLE machines ADD COLUMN name TEXT");
		}
		if (!columns.some(col => col.name === "guest"))
			this.sql.exec("ALTER TABLE machines ADD COLUMN guest TEXT NOT NULL DEFAULT 'alpine'");
		if (!columns.some(col => col.name === "instance")) {
			this.sql.exec("ALTER TABLE machines ADD COLUMN instance TEXT");
			this.sql.exec("UPDATE machines SET instance=id || id");
			this.sql.exec("CREATE UNIQUE INDEX instances ON machines(instance)");
			this.sql.exec("ALTER TABLE machines ADD COLUMN parent TEXT");
			this.sql.exec("ALTER TABLE machines ADD COLUMN pending INTEGER DEFAULT 0");
		}
	}
	full() {
		return this.sql.exec("SELECT (SELECT count(*) FROM machines WHERE instance IS NOT NULL) + (SELECT count(*) FROM checkpoints) AS n").one().n >= this.slots;
	}
	sandbox(id) {
		return this.env.SANDBOX.get(this.env.SANDBOX.idFromName(id));
	}
	async fetch(request) {
		const path = new URL(request.url).pathname;
		const { method } = request;
		// Keep registry identity checks and destructive lifecycle calls in order
		// with assignments. Re-read the registry when the preceding call ends.
		if (this.env.VOLUMES === "1" && method !== "GET") {
			let key = /^\/v1\/ssh-machines\/([a-f0-9]{64})$/.exec(path)?.[1];
			const target = /^\/v1\/machines\/([a-f0-9]{32}|[a-f0-9]{64})(?:\/(?:start|stop|restart|purge))?$/.exec(path)?.[1];
			if (target) key = this.sql.exec("SELECT owner FROM machines WHERE instance=? OR (id=? AND instance=id||id)",target,target).toArray()[0]?.owner;
			if (path === "/v1/workspace-disks") {
				const body = await request.clone().json();
				if (body.action === "attach" || body.action === "detach") key = body.key;
			}
			if (key) {
				const previous = this.machineActions.get(key) ?? Promise.resolve();
				const pending = previous.catch(() => {}).then(() => this.dispatch(request,path,method));
				this.machineActions.set(key,pending);
				try { return await pending; }
				finally { if (this.machineActions.get(key) === pending) this.machineActions.delete(key); }
			}
		}
		return this.dispatch(request,path,method);
	}
	async dispatch(request,path,method) {
		const [{ id: node }] = this.sql.exec("SELECT id FROM node WHERE slot = 1");
		const expected = request.headers.get("x-unkernel-node");
		if (expected && expected !== node) return failure(409, "worker identity changed");
		if (path === "/v1/workspace-disks/control" && method === "POST" && this.env.VOLUMES === "1")
			return this.env.CAPACITY.fetch("http://capacity/volumes/peer-control", {method, headers:{"content-type":request.headers.get("content-type") ?? ""}, body:request.body});
		if (path === "/v1/workspace-disks" && method === "POST" && this.env.VOLUMES === "1") {
			const body = await request.json();
			if (!/^[a-f0-9]{64}$/.test(body.owner)) return failure(400,"invalid owner");
			if (["list","create","create-formatted","delete","peer"].includes(body.action)) {
				const result = await this.env.CAPACITY.fetch("http://capacity/volumes/" + body.action, {method:"POST",body:JSON.stringify(body)});
				const response = new Response(result.body, result);
				response.headers.set("x-unkernel-disk-control","protobuf-v1");
				return response;
			}
			if (!["attach","detach"].includes(body.action)) return failure(400,"invalid disk operation");
			const [m] = this.sql.exec("SELECT id FROM machines WHERE owner=? AND instance=? AND pending=0",body.key,body.instance);
			if (!m) return failure(404,"unknown sandbox");
			return this.sandbox(m.id).fetch("http://sandbox/volume",{method:"POST",body:JSON.stringify(body)});
		}
		const share = /^\/v1\/disk-checkpoints\/([a-f0-9]{64})(?:\/(capture|fork))?$/.exec(path);
		if (share && (share[2] ? method === "POST" : method === "DELETE")) {
			const [, id, op = "delete"] = share;
			if (this.checkpointOperations.has(id)) return failure(409, "checkpoint operation in progress");
			this.checkpointOperations.add(id);
			try { return await checkpoint(this, request, id, op); }
			finally { this.checkpointOperations.delete(id); }
		}
		const cold = /^\/v1\/cold-import\/([a-f0-9]{64})\/([a-f0-9]{64})$/.exec(path);
		if (method === "POST" && cold) return restoreMachine(this, cold[1], cold[2]);
		const pinned = request.headers.get("x-unkernel-instance");
		const usage = /^\/v1\/ssh-machines\/([a-f0-9]{64})$/.exec(path);
		if (path === "/v1/ssh-node/resources" && method === "GET") {
			const reply = await this.env.CAPACITY.fetch("http://capacity/resources");
			if (!reply.ok) return failure(503, "worker capacity unavailable");
			const host = await reply.json();
			const available = Math.max(0, this.slots - this.sql.exec("SELECT (SELECT count(*) FROM machines WHERE instance IS NOT NULL) + (SELECT count(*) FROM checkpoints) AS n").one().n);
			return Response.json({ cpus: Math.min(host.cpus, available * this.cpus), cpu_overcommit: false,
				memory_bytes: Math.min(host.memory_bytes, available * this.memoryMiB * 1048576), disk_bytes: host.disk_bytes });
		}
		if (path === "/v1/ssh-node" && method === "GET")
			return Response.json({ id: node, keys: Array.from(this.sql.exec("SELECT owner FROM machines"), row => row.owner), relocation: 0 });
		if ((path === "/v1/ssh-node" && method === "POST") || (usage && method === "PUT")) {
			const spec = await request.json().catch(() => null);
			if (!spec) return failure(400, "missing machine configuration");
			if (typeof spec.guest !== "string" || !Object.hasOwn(this.env.CATALOG, spec.guest) || spec.cpus !== this.cpus || spec.memory_mib !== this.memoryMiB || (spec.network && this.env.NETWORK !== "1"))
				return failure(422, `requires a locally installed guest profile with ${this.cpus} CPUs and ${this.memoryMiB} MiB`);
			if (!Number.isInteger(spec.daily_seconds) || spec.daily_seconds < 1 || spec.daily_seconds > 86400)
				return failure(422, "invalid daily running time");
			const existing = usage && this.sql.exec("SELECT * FROM machines WHERE owner = ?", usage[1]).toArray()[0];
			if (!existing && (this.full() || (await this.env.IMPORTS.fetch("http://imports/pause-admission", { method: "HEAD" })).ok))
				return failure(429, "worker capacity reached");
			if (!usage) return Response.json(node);
			if (pinned && (!existing?.parent || existing.instance !== pinned)) return failure(409, "branch changed");
			if (existing && existing.guest !== spec.guest) return failure(409, "guest profile changed");
			if (existing?.pending) return failure(409, "branch capture in progress");
			const id = existing?.id ?? randomId();
			const instance = existing?.instance ?? (randomId() + randomId());
			if (!existing?.instance) {
				if (this.full()) return failure(429, "worker capacity reached");
				this.sql.exec("INSERT INTO machines(owner,id,instance,guest) VALUES(?,?,?,?) ON CONFLICT(owner) DO UPDATE SET instance=excluded.instance", usage[1], id, instance, spec.guest);
			}
			const started = await this.sandbox(id).fetch("http://sandbox/claim", {
				method: "POST", body: JSON.stringify({ guest: spec.guest, seconds: spec.daily_seconds, network: !!spec.network, owner: usage[1], instance })
			});
			return started.ok ? Response.json({ id: instance }) : started;
		}
		if (usage && method === "GET") {
			const [machine] = this.sql.exec("SELECT * FROM machines WHERE owner = ?", usage[1]);
			if (!machine || machine.pending) return failure(404, "unknown owner");
			if (!machine.instance) return Response.json({ id: null, state: null });
			const status = await this.sandbox(machine.id).fetch("http://sandbox/status");
			return Response.json({ id: machine.instance, parent_id: machine.parent, name: machine.name ?? (machine.guest + "-" + machine.id.slice(0, 16)),
				disk_node: this.env.VOLUMES === "1" && this.env.CATALOG[machine.guest]?.system !== "zircon" && !this.env.WRITABLE_DISKS?.[machine.instance] ? node : null,
				cpus: this.cpus, memory_mib: this.memoryMiB, ...await status.json() });
		}
		const fork = /^\/v1\/ssh-machines\/([a-f0-9]{64})\/instances\/([a-f0-9]{64})\/branches\/([a-f0-9]{64})$/.exec(path);
		if (fork && method === "POST") {
			const [, owner, instance, child] = fork;
			const [source] = this.sql.exec("SELECT id,guest FROM machines WHERE owner=? AND instance=? AND pending=0", owner, instance);
			if (!source) return failure(404, "unknown parent");
			if (this.full()) return failure(429, "worker capacity reached");
			const id = randomId(), childInstance = randomId() + randomId();
			if (!this.sql.exec("INSERT OR IGNORE INTO machines(owner,id,instance,parent,guest,pending) VALUES(?,?,?,?,?,1) RETURNING id",
				child, id, childInstance, instance, source.guest).toArray().length) return failure(409, "child already exists");
			try {
				const res = await this.sandbox(source.id).fetch("http://parent/fork/" + id, {
					method: "POST", body: JSON.stringify({ owner: child, instance: childInstance })
				});
				if (!res.ok) throw new Error(await res.text());
				this.sql.exec("UPDATE machines SET pending=0 WHERE id=?", id);
				return Response.json({ id: childInstance }, { status: 201 });
			} catch (error) {
				await this.sandbox(id).fetch("http://child/purge");
				this.sql.exec("DELETE FROM machines WHERE id=? AND pending=1", id);
				return failure(409, String(error));
			}
		}
		const monitorId = path === "/v1/events" && method === "GET" && new URL(request.url).searchParams.get("monitor");
		if (monitorId && /^[a-f0-9]{64}$/.test(monitorId)) {
			const [m] = this.sql.exec("SELECT id FROM machines WHERE instance=? AND pending=0", monitorId);
			return m ? this.sandbox(m.id).fetch("http://sandbox/monitor") : failure(404, "unknown instance");
		}
		const target = /^\/v1\/machines\/([a-f0-9]{32}|[a-f0-9]{64})(?:\/(herder|herdr|tcp\/\d{1,5}|terminals|logs|start|stop|restart|purge|exec|files|rex\/(?:status|dial)))?$/.exec(path);
		if (target) {
			const [, key, op] = target;
			const [m] = this.sql.exec("SELECT * FROM machines WHERE (instance=? OR (id=? AND instance=id||id)) AND pending=0", key, key);
			if (!m) return failure(404, "unknown instance");
			const box = this.sandbox(m.id);
			if (method === "DELETE" && (!op || op === "purge")) {
				const stopped = await box.fetch("http://sandbox/retire");
				if (!stopped.ok) return stopped;
				if (m.parent || op === "purge") {
					const purged = await box.fetch("http://sandbox/purge");
					if (!purged.ok) return purged;
					this.sql.exec("DELETE FROM machines WHERE instance=?", m.instance);
				} else this.sql.exec("UPDATE machines SET instance=NULL WHERE instance=?", m.instance);
				return new Response(null, { status: 204 });
			}
			if ((op === "exec" && method === "POST") || (op === "files" && ["GET", "PUT"].includes(method))) return box.fetch(request);
			if (method === "POST" && op === "herder") return box.fetch("http://sandbox/herder", { method });
			if (method === "POST" && ["stop","start","restart"].includes(op)) return box.fetch("http://sandbox/" + op);
			if (method === "GET" && !op) return box.fetch("http://sandbox/status");
			if (method === "GET" && (op === "terminals" || op === "herdr" || op === "logs" || op?.startsWith("tcp/") || op?.startsWith("rex/"))) return box.fetch(request);
		}
		return failure(404, "unknown worker endpoint");
	}
}
