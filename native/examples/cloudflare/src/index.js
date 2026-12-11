// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The unkernel machine API (js/workerd/worker.js) over Cloudflare containers:
// each SSH owner gets a Durable Object that runs one Debian container of this
// Worker's instance type. A stopped container keeps /home as an R2 backup,
// restored into the current image at the next start.
import { DirectoryBackup, SandboxBackupError } from "@cloudflare/sandbox";
import { DurableObject } from "cloudflare:workers";

export { DirectoryBackupGateway } from "@cloudflare/sandbox";

const failure = (status, error) => Response.json({ error }, { status });
const randomId = () => crypto.randomUUID().replaceAll("-", "");
const HOUR = 3600000, DAY = 86400000;
// Snapshot and stop a container this long after its last session closed.
const IDLE_MS = 30 * 60000;
const USER = { HOME: "/home/user", USER: "user", LOGNAME: "user", SHELL: "/bin/bash", LANG: "C.UTF-8", TERM: "xterm-256color" };
const SIZES = { basic: [1024, 4000], "standard-1": [4096, 8000], "standard-2": [6144, 12000] };

export default {
	fetch(request, env) {
		if (!env.TOKEN || request.headers.get("Authorization") !== "Bearer " + env.TOKEN)
			return failure(401, "worker authentication required");
		return env.REGISTRY.getByName("node").fetch(request);
	}
};

export class Registry extends DurableObject {
	constructor(ctx, env) {
		super(ctx, env);
		this.sql = ctx.storage.sql;
		this.slots = Number(env.SLOTS);
		this.sql.exec("CREATE TABLE IF NOT EXISTS node (slot INTEGER PRIMARY KEY, id TEXT NOT NULL)");
		this.sql.exec("INSERT OR IGNORE INTO node VALUES (1, ?)", randomId());
		this.sql.exec("CREATE TABLE IF NOT EXISTS machines (owner TEXT PRIMARY KEY, id TEXT UNIQUE NOT NULL, instance TEXT UNIQUE)");
	}
	used() {
		return this.sql.exec("SELECT count(*) AS n FROM machines WHERE instance IS NOT NULL").one().n;
	}
	sandbox(id) {
		return this.env.SANDBOX.getByName(id);
	}
	async fetch(request) {
		const url = new URL(request.url), path = url.pathname, { method } = request;
		const node = this.sql.exec("SELECT id FROM node WHERE slot = 1").one().id;
		const expected = request.headers.get("x-unkernel-node");
		if (expected && expected !== node) return failure(409, "worker identity changed");
		const [mib, disk] = SIZES[this.env.INSTANCE];
		if (path === "/v1/ssh-node" && method === "GET")
			return Response.json({ id: node, keys: Array.from(this.sql.exec("SELECT owner FROM machines"), row => row.owner), relocation: 0 });
		if (path === "/v1/ssh-node/resources" && method === "GET") {
			const free = Math.max(0, this.slots - this.used());
			return Response.json({ cpus: free, cpu_overcommit: false, memory_bytes: free * mib * 1048576, disk_bytes: free * disk * 1000000 });
		}
		const usage = /^\/v1\/ssh-machines\/([a-f0-9]{64})$/.exec(path);
		if ((path === "/v1/ssh-node" && method === "POST") || (usage && method === "PUT")) {
			const spec = await request.json().catch(() => null);
			if (spec?.guest !== this.env.INSTANCE) return failure(422, `this worker hosts the ${this.env.INSTANCE} profile`);
			if (!Number.isInteger(spec.daily_seconds) || spec.daily_seconds < 1 || spec.daily_seconds > 86400)
				return failure(422, "invalid daily running time");
			const existing = usage && this.sql.exec("SELECT * FROM machines WHERE owner = ?", usage[1]).toArray()[0];
			if (!existing?.instance && this.used() >= this.slots) return failure(429, "worker capacity reached");
			if (!usage) return Response.json(node);
			const id = existing?.id ?? randomId();
			const instance = existing?.instance ?? randomId() + randomId();
			if (!existing?.instance)
				this.sql.exec("INSERT INTO machines(owner,id,instance) VALUES(?,?,?) ON CONFLICT(owner) DO UPDATE SET instance=excluded.instance", usage[1], id, instance);
			const started = await this.sandbox(id).claim(spec.daily_seconds);
			return started.error ? failure(started.status, started.error) : Response.json({ id: instance });
		}
		if (usage && method === "GET") {
			const machine = this.sql.exec("SELECT * FROM machines WHERE owner = ?", usage[1]).toArray()[0];
			if (!machine) return failure(404, "unknown owner");
			if (!machine.instance) return Response.json({ id: null, state: null });
			return Response.json({ id: machine.instance, parent_id: null, name: this.env.INSTANCE + "-" + machine.id.slice(0, 16),
				cpus: 1, memory_mib: mib, ...await this.sandbox(machine.id).status() });
		}
		const target = /^\/v1\/machines\/([a-f0-9]{64})(?:\/(terminals|logs|start|stop|restart|purge|tcp\/\d{1,5}|rex\/(?:status|dial)|herdr))?$/.exec(path);
		if (!target) return failure(404, "unknown worker endpoint");
		const [, instance, op] = target;
		const machine = this.sql.exec("SELECT * FROM machines WHERE instance = ?", instance).toArray()[0];
		if (!machine) return failure(404, "unknown instance");
		const box = this.sandbox(machine.id);
		if (method === "DELETE" && (!op || op === "purge")) {
			await box.stop(op === "purge");
			// Deleting keeps /home for the owner's next login; purge drops it.
			if (op === "purge") this.sql.exec("DELETE FROM machines WHERE instance = ?", instance);
			else this.sql.exec("UPDATE machines SET instance = NULL WHERE instance = ?", instance);
			return new Response(null, { status: 204 });
		}
		if (method === "POST" && op === "stop") return (await box.stop(false), new Response(null, { status: 204 }));
		if (method === "POST" && (op === "start" || op === "restart")) {
			if (op === "restart") await box.stop(false);
			const started = await box.claim();
			return started.error ? failure(started.status, started.error) : Response.json({ started: true });
		}
		if (method === "GET" && !op) return Response.json(await box.status());
		if (method === "GET" && op) return box.fetch(request);
		return failure(404, "unknown worker endpoint");
	}
}

export class Sandbox extends DurableObject {
	constructor(ctx, env) {
		super(ctx, env);
		this.container = ctx.container;
		this.sessions = 0;
		this.log = "";
		this.run = Date.now();
		this.queue = Promise.resolve();
		this.backups = new DirectoryBackup(ctx.container, ctx.exports.DirectoryBackupGateway, { binding: "BACKUPS", prefix: env.INSTANCE + "/" });
	}
	// Serialize starts, stops and snapshots so that a stop never races a start.
	exclusive(operation) {
		const result = this.queue.then(operation);
		this.queue = result.then(() => {}, () => {});
		return result;
	}
	note(line) {
		this.log += line + "\r\n";
		console.log(line);
	}
	// Today's running-time allowance; the first claim of a UTC day starts it.
	async lease(seconds, claim = false) {
		const now = Date.now(), day = Math.floor(now / DAY);
		let lease = await this.ctx.storage.get("lease");
		if (!lease || lease.day !== day) {
			seconds ??= lease?.seconds ?? 3600;
			lease = { day, deadline: now + seconds * 1000, seconds };
			if (claim) await this.ctx.storage.put("lease", lease);
		}
		return lease;
	}
	// Launch the container and return: the gateway's claim request times out
	// before a cold image pull ends. Terminals wait for readiness instead.
	async claim(seconds) {
		const lease = await this.lease(seconds, true);
		if (lease.deadline <= Date.now()) return { status: 429, error: "daily running time exhausted" };
		try {
			await this.exclusive(() => this.launch());
		} catch (error) {
			this.note("unkernel: the container did not start: " + error.message);
			return { status: 503, error: "container start failed: " + error.message };
		}
		await this.touch();
		return {};
	}
	async launch() {
		if (this.container.running) {
			// After an eviction the running container needs a fresh probe.
			if (!this.readying) this.watch(this.waitReady());
			return;
		}
		this.log = "";
		this.run = Date.now();
		// "home" is the R2 backup of /home, restored into the current image.
		// "snapshot" is a whole container from before those backups: it starts
		// once, and its /home becomes a backup at the next stop.
		const legacy = await this.ctx.storage.get("snapshot");
		const fresh = async () => {
			this.note("unkernel: your saved container has expired; starting from the image");
			await this.ctx.storage.delete("snapshot");
			this.boot();
			return this.waitReady(true);
		};
		try {
			this.boot(legacy);
			this.watch(this.waitReady(!legacy).catch(error => {
				// Snapshots expire 30 days after their last restore.
				if (legacy && /not found/i.test(error.message)) return fresh();
				throw error;
			}));
		} catch (error) {
			if (!legacy || !/not found/i.test(error.message)) throw error;
			this.watch(fresh());
		}
	}
	watch(readying) {
		this.readying = readying;
		this.ctx.waitUntil(readying.catch(error => {
			if (this.readying === readying) this.readying = undefined;
			this.note("unkernel: the container did not start: " + error.message);
		}));
	}
	boot(snapshot) {
		this.ready = false;
		const options = { instance: this.env.INSTANCE, enableInternet: true, labels: { profile: this.env.INSTANCE } };
		this.note(`unkernel: starting a ${this.env.INSTANCE} container` + (snapshot ? " from your saved container" : ""));
		this.container.start(snapshot ? { ...options, containerSnapshot: { id: snapshot } } : { ...options, image: this.container.images.sandbox });
	}
	async waitReady(restore = false) {
		const deadline = Date.now() + 600000;
		for (;;) {
			try {
				const probe = await this.container.exec(["true"]);
				if (await probe.exitCode === 0) break;
			} catch (error) {
				if (!this.container.running || Date.now() > deadline) throw error;
			}
			await new Promise(resolve => setTimeout(resolve, 500));
		}
		// No session has started yet, so /home can be swapped in whole.
		const home = restore && await this.ctx.storage.get("home");
		if (home) {
			this.note("unkernel: restoring your files");
			try {
				await this.backups.restore(home);
			} catch (error) {
				if (!SandboxBackupError.is(error) || error.code !== "BACKUP_NOT_FOUND") throw error;
				this.note("unkernel: your saved files are gone; starting with a new home directory");
				await this.ctx.storage.delete("home");
			}
		}
		// The alarm backs up and stops an idle container; this is a backstop.
		await this.container.setInactivityTimeout(IDLE_MS + HOUR);
		this.ready = true;
		this.note("unkernel: container ready");
	}
	// Whether the container became ready within ms; the gateway retries otherwise.
	async readyWithin(ms) {
		if (this.ready) return true;
		await this.exclusive(() => this.launch()).catch(() => {});
		if (!this.readying) return this.ready;
		let timer;
		const timeout = new Promise(resolve => { timer = setTimeout(resolve, ms, false); });
		try {
			return await Promise.race([this.readying.then(() => true, () => false), timeout]);
		} finally {
			clearTimeout(timer);
		}
	}
	async stop(purge) {
		await this.exclusive(async () => {
			const previous = await this.ctx.storage.get("home");
			// Back up /home only after a complete start: a failed restore must
			// not replace the saved files with the image's.
			if (this.container.running && this.ready && !purge) {
				try {
					const home = await this.backups.backup({ dir: "/home", name: this.ctx.id.toString(), exclude: ["user/.cache/"] });
					await this.ctx.storage.put("home", home);
					await this.ctx.storage.delete("snapshot");
					console.log(`/home backup ${home.id}: ${home.size} bytes`);
					if (previous) await this.backups.delete(previous).catch(error => console.error("old backup:", error));
				} catch (error) {
					// Never drop the user's files: keep the whole container instead.
					console.error("/home backup failed:", error);
					try {
						const snapshot = await this.container.snapshotContainer({ name: this.ctx.id.toString().slice(0, 32) });
						await this.ctx.storage.put("snapshot", snapshot.id);
					} catch (error) {
						console.error("snapshot failed:", error);
					}
				}
			}
			if (this.container.running) await this.container.destroy();
			this.ready = false;
			this.readying = undefined;
			if (purge) {
				if (previous) await this.backups.delete(previous).catch(error => console.error("backup delete:", error));
				await this.ctx.storage.deleteAll();
			}
		});
	}
	// Record activity and keep the alarm armed for the idle and daily limits.
	async touch() {
		await this.ctx.storage.put("active", Date.now());
		const lease = await this.lease();
		const next = Math.min(Date.now() + 60000, lease.deadline);
		const pending = await this.ctx.storage.getAlarm();
		if (pending === null || pending > next) await this.ctx.storage.setAlarm(next);
	}
	async alarm() {
		if (!this.container.running) return;
		const lease = await this.lease();
		const idle = this.sessions === 0 && Date.now() - (await this.ctx.storage.get("active") ?? 0) > IDLE_MS;
		if (lease.deadline <= Date.now() || idle) return this.stop(false);
		if (this.sessions) await this.ctx.storage.put("active", Date.now());
		await this.ctx.storage.setAlarm(Math.min(Date.now() + 60000, lease.deadline));
	}
	async status() {
		const lease = await this.lease();
		return { state: this.container.running ? "running" : "exited", network: null, can_share: false, can_branch: false,
			disk_bytes: SIZES[this.env.INSTANCE][1] * 1000000, remaining_seconds: Math.max(0, Math.ceil((lease.deadline - Date.now()) / 1000)) };
	}
	async fetch(request) {
		const url = new URL(request.url);
		if (url.pathname.endsWith("/logs")) {
			let offset = Number(url.searchParams.get("offset"));
			if (url.searchParams.get("run") !== String(this.run) || !Number.isSafeInteger(offset) || offset > this.log.length) offset = this.log.length;
			if (url.searchParams.has("follow") && offset === this.log.length) await new Promise(resolve => setTimeout(resolve, 500));
			return new Response(this.log.slice(offset), { headers: { "x-log-run": String(this.run), "x-log-offset": String(offset) } });
		}
		if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") return new Response(null, { status: 426 });
		const rex = /\/rex\/(status|dial)$/.exec(url.pathname)?.[1];
		const herdr = url.pathname.endsWith("/herdr");
		const tcp = /\/tcp\/(\d+)$/.exec(url.pathname);
		if (tcp && (!Number(tcp[1]) || Number(tcp[1]) > 65535)) return new Response("invalid port", { status: 400 });
		if (!this.container.running) return new Response("container stopped", { status: 503 });
		// The gateway's Herdr bridge retries a 409 until the container is ready.
		if (herdr) return await this.readyWithin(10000) ? this.herdr(url) : new Response("container starting", { status: 409 });
		if (!await this.readyWithin(10000)) {
			// A close without output makes the gateway check the state and retry.
			const [client, server] = Object.values(new WebSocketPair());
			server.accept();
			server.close(1013, "container starting");
			return new Response(null, { status: 101, webSocket: client });
		}
		return rex ? this.rex(rex) : tcp ? this.forward(Number(tcp[1])) : this.terminal(url);
	}
	// Each socket counts as a session until it closes.
	socket(process, abort) {
		const [client, server] = Object.values(new WebSocketPair());
		server.binaryType = "arraybuffer";
		server.accept();
		this.sessions++;
		let exited = false, open = true;
		const done = () => { exited = true; };
		process.exitCode.then(done, done);
		const close = () => {
			if (!open) return;
			open = false;
			this.sessions--;
			if (!exited) abort.abort();
			this.ctx.waitUntil(this.touch());
		};
		server.addEventListener("close", close);
		server.addEventListener("error", close);
		return { client, server, close };
	}
	async terminal(url) {
		const size = (value, fallback) => Math.min(1000, Math.max(1, Number(value) || fallback));
		const abort = new AbortController();
		const shell = await this.container.exec(["/bin/bash", "-l"], {
			pty: { cols: size(url.searchParams.get("cols"), 80), rows: size(url.searchParams.get("rows"), 24) },
			env: USER, user: "user", cwd: "/home/user", signal: abort.signal
		});
		const { client, server, close } = this.socket(shell, abort);
		const input = shell.stdin.getWriter();
		server.addEventListener("message", ({ data }) => {
			if (typeof data !== "string") return void input.write(new Uint8Array(data)).catch(() => {});
			try {
				const { cols, rows } = JSON.parse(data);
				if (Number.isInteger(cols) && Number.isInteger(rows)) shell.resize(size(cols, 80), size(rows, 24));
			} catch {}
		});
		this.ctx.waitUntil((async () => {
			try {
				for await (const chunk of shell.stdout) server.send(chunk);
				server.close(1000, "shell exited");
			} catch {
				server.close(1011, "terminal output failed");
			}
			close();
		})());
		return new Response(null, { status: 101, webSocket: client });
	}
	// The user's Rex server, as js/workerd/rex.js runs it: "ready", stdout as
	// binary frames, stderr as "stderr:" text, then "exit:N".
	async rex(op) {
		const abort = new AbortController();
		const child = await this.container.exec(["/usr/local/bin/rex", "--timeout", "120s", "__internal", op === "status" ? "autostart-status" : "dial-stdio"],
			{ stdin: "pipe", env: USER, user: "user", cwd: "/home/user", signal: abort.signal });
		const { client, server, close } = this.socket(child, abort);
		const input = child.stdin.getWriter();
		server.addEventListener("message", ({ data }) => {
			if (typeof data !== "string") input.write(new Uint8Array(data)).catch(() => {});
			else if (data === "eof") input.close().catch(() => {});
		});
		server.send("ready");
		this.ctx.waitUntil((async () => {
			const text = new TextDecoder();
			try {
				await Promise.all([
					(async () => { for await (const chunk of child.stdout) server.send(chunk); })(),
					(async () => { for await (const chunk of child.stderr) server.send("stderr:" + text.decode(chunk)); })()
				]);
				server.send("exit:" + await child.exitCode);
			} catch {}
			server.close(1000);
			close();
		})());
		return new Response(null, { status: 101, webSocket: client });
	}
	// herdr-core for the gateway's Herdr bridge (herdr.rs): stdout and stderr
	// frames tagged 0 and 1, then "exit:N".
	async herdr(url) {
		const op = url.searchParams.get("op"), session = url.searchParams.get("session");
		if (session !== null && (op !== "connect" || !/^[a-z0-9][a-z0-9_.-]{0,31}$/.test(session)))
			return new Response(null, { status: 400 });
		const command = { connect: ["/usr/local/bin/herdr-core", "connect", ...(session === null ? [] : ["--session", session])],
			version: ["/usr/local/bin/herdr-core", "--version"], platform: ["uname", "-sm"],
			locate: ["sh", "-c", 'command -v herdr-core || exit 127'] }[op];
		if (!command) return new Response(null, { status: 400 });
		const abort = new AbortController();
		const child = await this.container.exec(command, { stdin: "pipe", env: USER, user: "user", cwd: "/home/user", signal: abort.signal });
		const { client, server, close } = this.socket(child, abort);
		const input = child.stdin.getWriter();
		let eof = false;
		server.addEventListener("message", ({ data }) => {
			if (eof || (typeof data === "string" && data !== "eof")) return void server.close(1008, "invalid Herdr input");
			if (data === "eof") {
				eof = true;
				input.close().catch(() => {});
			} else input.write(new Uint8Array(data)).catch(() => {});
		});
		const relay = async (stream, tag) => {
			for await (const chunk of stream) {
				const frame = new Uint8Array(chunk.length + 1);
				frame[0] = tag;
				frame.set(chunk, 1);
				server.send(frame);
			}
		};
		this.ctx.waitUntil((async () => {
			try {
				await Promise.all([relay(child.stdout, 0), relay(child.stderr, 1)]);
				server.send("exit:" + await child.exitCode);
				server.close(1000);
			} catch {
				server.close(1011, "Herdr guest process unavailable");
			}
			close();
		})());
		return new Response(null, { status: 101, webSocket: client });
	}
	// A guest port: connect first, then mark the stream with RS so that the
	// gateway hears "ready" only for a live connection.
	async forward(port) {
		const abort = new AbortController();
		const relay = await this.container.exec(["bash", "-c", 'exec 3<>/dev/tcp/127.0.0.1/"$1" || exit 1; printf "\\036"; exec socat - FD:3', "forward", String(port)],
			{ stdin: "pipe", stderr: "ignore", user: "user", signal: abort.signal });
		const { client, server, close } = this.socket(relay, abort);
		const input = relay.stdin.getWriter();
		server.addEventListener("message", ({ data }) => {
			if (typeof data !== "string") input.write(new Uint8Array(data)).catch(() => {});
			else if (data === "eof") input.close().catch(() => {});
		});
		this.ctx.waitUntil((async () => {
			let ready = false;
			try {
				for await (let chunk of relay.stdout) {
					if (!ready) {
						if (chunk[0] !== 0x1e) break;
						ready = true;
						server.send("ready");
						chunk = chunk.subarray(1);
					}
					if (chunk.length) server.send(chunk);
				}
				if (ready) server.send("eof");
				else server.send(`connection to port ${port} refused`);
				server.close(1000);
			} catch {
				server.close(1011, "guest connection failed");
			}
			close();
		})());
		return new Response(null, { status: 101, webSocket: client });
	}
}
