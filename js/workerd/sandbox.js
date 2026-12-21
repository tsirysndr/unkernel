// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { RemoteDisk } from "./remote-disk.js";
import { savedBsdBase } from "./bsd-base.js";
import kernelModule from "kernel.wasm";
import { herdrSocket } from "./herdr.js";
import { startHerdrTui } from "./herdr-tui.js";
import mountVolume from "../../native/scripts/mount-managed-volume" with { type: "text" };
import { sdkOperation } from "./sdk.js";
import { Kernel, bundledBoot } from "../core/kernel.ts";
import { BaseDisk, HttpBase, SparseBase } from "../core/block.ts";
import { readKwsparse } from "../core/kwsparse.ts";
import { openSqliteDisk } from "./disk.ts";

import { VsockHost } from "../core/vsock.ts";
import { execSubprocess, watchDefaultUser } from "../core/tty.ts";
import { copyStoppedDisk, forkSandbox, importCheckpoint, readCheckpoint } from "./branch.js";
import { spawnCpu, workerdClock } from "./cpu.js";
import { guestNetwork } from "./network.js";
import { rexSocket } from "./rex.js";
import { importDisk, sha256 } from "./cold-import.js";
import { bsdVolumeHook, guestSocket, monitor, setupHerder, syncGuest } from "./dashboard.js";

export class Sandbox {
	constructor(ctx, env) {
		this.ctx = ctx;
		this.env = env;
		this.output = new Uint8Array();
		this.serial = new Set();
		this.offset = 0;
		this.run = Date.now();
	}
	volume(action, body) {
		return this.env.CAPACITY.fetch("http://capacity/volumes/" + action, {method:"POST", body:JSON.stringify(body)});
	}
	async start() {
		this.cleanVolumeStop = false;
		const attachments = [];
		const close = () => Promise.all(attachments.map(async disk => {
			await disk.tail;
			try {
				if (disk.managed && this.cleanVolumeStop) await disk.asWritableDevice().flush();
			} finally { await disk.close(); }
			if (disk.managed && this.cleanVolumeStop) {
				const result = await this.volume("release", disk.managed);
				if (!result.ok) throw Error("volume requires recovery");
			}
		}));
		try {
			await this.boot(attachments, close);
		} catch (error) {
			await close();
			throw error;
		}
	}
	async boot(attachments, close) {
		const spec = await this.ctx.storage.get("spec");
		const image = savedBsdBase(this.env.CATALOG[spec.guest ?? "alpine"], this.ctx.storage.sql);
		if (!image) throw new Error("guest root image is unavailable");
		this.system = image.system;
		const restore = readCheckpoint(this.ctx.storage.sql);
		const cpus = Number(this.env.CPUS);
		let { cmdline, initrd, datadisk } = bundledBoot(kernelModule);
		const disks = [];
		const mountOnBoot = [];
		const openRemote = async (uri, writable, token) => {
			const disk = await RemoteDisk.open(this.env.DISK_NET, uri, writable, token);
			attachments.push(disk);
			return disk;
		};
		const openImage = async descriptor => {
			if (descriptor.uri) {
				const disk = await openRemote(descriptor.uri, false);
				disk.identity = descriptor.digest;
				return disk;
			}
			const base = await HttpBase.open("http://images/" + descriptor.path, {
				fetch: (url, options) => this.env.IMAGES.fetch(url, { headers: options.headers }),
				strict: true, prefetch: false
			});
			base.identity = descriptor.digest;
			return base;
		};
		if (this.system === "zircon") {
			const saved = await this.ctx.storage.get("coldZbi");
			if (saved) {
				initrd = new Uint8Array(saved.bytes);
				let offset = 0;
				for (const row of this.ctx.storage.sql.exec("SELECT data FROM cold_zbi ORDER BY part")) {
					initrd.set(new Uint8Array(row.data), offset);
					offset += row.data.byteLength;
				}
				if (offset !== saved.bytes || await sha256(initrd) !== saved.digest) throw new Error("invalid saved Zircon boot image");
			} else {
				const response = await this.env.IMAGES.fetch("http://images/" + image.path);
				if (!response.ok) throw new Error("Zircon boot image is unavailable");
				// Read the ZBI in chunks: workerd limits a single response.arrayBuffer().
				const bytes = Number(response.headers.get("Content-Length"));
				if (!Number.isSafeInteger(bytes) || bytes <= 0) throw new Error("invalid boot image length");
				initrd = new Uint8Array(bytes);
				let offset = 0;
				for await (const chunk of response.body) { initrd.set(chunk, offset); offset += chunk.length; }
				if (offset !== bytes) throw new Error("incomplete boot image");
			}
			this.diskBytes = initrd.length;
		} else {
			let base = await openImage(image);
			if (this.system === "linux") {
				disks.push(new BaseDisk(base));
				base = SparseBase.fromKwsparse(await readKwsparse(datadisk));
				base.identity = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", datadisk)), b => b.toString(16).padStart(2, "0")).join("");
			} else {
				cmdline = { freebsd: "vfs.root.mountfrom=ufs:/dev/kwblk0", netbsd: "root=ld0a", openbsd: "",
					xnu: "fips_mode=64 rd=uuid boot-uuid=" + image.uuid + (cpus > 1 ? " cpu_boot_timeout_secs=60" : "") }[this.system];
			}
			const disk = await openSqliteDisk(this.ctx.storage, base);
			disks.push(disk);
			this.diskBytes = disk.size;
			this.rootDisk = disk;
			if (image.kexts) disks.push(new BaseDisk(await openImage(image.kexts)));
			const writable = this.env.WRITABLE_DISKS?.[spec.instance];
			this.extraDisks = [];
			if (writable) this.extraDisks.push((await openRemote(writable,true)).asWritableDevice());
			if (this.env.VOLUMES === "1" && !writable) {
				const instance = spec.instance;
				const list = await this.volume("assignments",{instance});
				if (!list.ok) throw Error("cannot list assigned disks");
				for (const assignment of await list.json()) {
					const response = await this.volume("open",{instance,...assignment});
					if (!response.ok) throw Error("attached disk unavailable or requires recovery");
					const {uri,token} = await response.json();
					const disk = await openRemote(uri,true,token);
					disk.managed = {token,instance};
					this.extraDisks.push(disk.asWritableDevice());
					if (assignment.filesystem) mountOnBoot.push(assignment);
				}
			}
			disks.push(...this.extraDisks);
		}
		if (await this.ctx.storage.get("diskBytes") !== this.diskBytes)
			await this.ctx.storage.put("diskBytes", this.diskBytes);
		this.host = new VsockHost({ send: packet => this.kernel.vsock.deliver(packet) });
		watchDefaultUser(this.host, console.error);
		this.net = spec.network ? await guestNetwork(this, spec) : undefined;
		// Starnix waits for its board Ethernet device before starting the console.
		// An unplugged NIC satisfies device discovery without forwarding any frames.
		if (!this.net && this.system === "zircon") this.net = { mac: Uint8Array.of(2, 0, 0, 0, 0, 1), send() {} };
		// workerd forbids blocking Atomics.wait on the service isolate. Use the
		// kernel's spinning lock path and keep idle waits on the host event loop.
		const clock = cpus > 1 ? workerdClock() : undefined;
		this.kernel = new Kernel({ initrd, pollSharedMemory: true, monotonicNow: clock?.now,
			cmdline: this.system === "linux" && cpus > 1 ? [cmdline, "kw_spin_us=0"].filter(Boolean).join(" ") : cmdline,
			net: this.net, module: kernelModule, restore, vsock: true,
			onVsockPacket: packet => this.host.receive(packet), onVsockInit: (cid, max) => this.host.deviceReady(cid, max), cpus, spawnCpu: this.env.CPU && (init => spawnCpu(this.env.CPU, init, clock)), memoryMiB: Number(this.env.MEMORY_MIB),
			onStage: stage => { if (stage === "start" && restore) this.ctx.storage.sql.exec("DROP TABLE IF EXISTS checkpoint"); },
			disks, jit: true, jitCompileModule: bytes => this.env.CPU.newWasmModule(bytes), write: bytes => {
				this.offset += bytes.length;
				const tail = bytes.subarray(-32768);
				const previous = this.output.subarray(Math.max(0, this.output.length + tail.length - 32768));
				this.output = new Uint8Array(previous.length + tail.length);
				this.output.set(previous);
				this.output.set(tail, previous.length);
				for (const socket of this.serial) { try { socket.send(bytes); } catch { this.serial.delete(socket); } }
			} });
		this.finished = this.kernel.boot().then(result => { this.error = result.reason; })
			.catch(error => { this.error = String(error); console.error(error.stack); })
			.finally(() => {
				this.enrollment?.abort();
				this.net?.close?.();
				if (this.tunnel) { this.ctx.waitUntil(this.tunnel.close()); this.tunnel = undefined; }
				this.host.shutdown();
				for (const socket of this.serial) socket.close(1001, "guest exited");
				this.serial.clear();
				return close();
			});
		this.ctx.waitUntil(this.finished);
		this.managedMounts = mountOnBoot;
		this.disksReady = !mountOnBoot.length;
		this.mounting = this.runVolumeHooks("mount").then(ok => this.disksReady = ok);
		this.ctx.waitUntil(this.mounting);
		if (this.system === "linux" && !restore) {
			this.ctx.waitUntil(startHerdrTui(this.host).catch(error => console.warn("Herdr TUI startup:", error.message)));
		}
	}
	async runVolumeHooks(operation) {
		let ok = true;
		for (const {disk,filesystem} of this.managedMounts ?? []) {
			try {
				if (this.system !== "linux") {
					await bsdVolumeHook(this, mountVolume, disk, filesystem, operation);
					continue;
				}
				const result = await execSubprocess(this.host, "/bin/sh", ["-s", "--", disk, filesystem, operation],
					{user:"root", input:mountVolume, timeout:120000, maxBuffer:65536});
				if (result.exitCode !== 0) throw Error(`exit ${result.exitCode}: ${result.stderr.slice(-512)}`);
			} catch (error) {
				console.error("Managed volume", disk, operation, error.message);
				ok = false;
			}
		}
		return ok;
	}
	async prepareVolumeStop() {
		await this.mounting;
		return await this.runVolumeHooks("release") && await syncGuest(this);
	}
	// Persist the deadline so a worker process restart cannot renew today's allowance.
	async claim(seconds) {
		const now = Date.now();
		const day = Math.floor(now / 86400000);
		let lease = await this.ctx.storage.get("lease");
		if (!lease || lease.day !== day) {
			lease = { day, deadline: now + seconds * 1000, seconds };
			await this.ctx.storage.put("lease", lease);
		}
		if (lease.deadline <= now) return Response.json({ error: "daily running time exhausted" }, { status: 429 });
		const expires = Math.min(lease.deadline, (day + 1) * 86400000);
		await this.scheduleAlarm(expires);
		if (this.error) {
			this.starting = undefined;
			this.error = undefined;
			this.output = new Uint8Array();
			this.offset = 0;
			this.run = now;
		}
		await (this.starting ??= this.start().catch(error => { this.error = String(error); throw error; }));
		if (!await this.mounting) return new Response("Managed disk could not be mounted", {status:503});
		if (this.system === "freebsd") await this.scheduleAlarm(Math.min(expires, now + 30000));
		return Response.json({ started: true });
	}
	async scheduleAlarm(deadline) {
		const pending = await this.ctx.storage.getAlarm();
		if (pending === null || pending > deadline) await this.ctx.storage.setAlarm(deadline);
	}
	async alarm() {
		const lease = await this.ctx.storage.get("lease");
		if (!lease || !this.kernel || this.error) return;
		if (Math.floor(Date.now() / 86400000) > lease.day) {
			await this.claim(lease.seconds);
			return;
		}
		const now = Date.now();
		if (now < lease.deadline) {
			const expires = Math.min(lease.deadline, (lease.day + 1) * 86400000);
			const writeback = this.system === "freebsd";
			await this.ctx.storage.setAlarm(writeback ? Math.min(expires, now + 30000) : expires);
			if (writeback) await this.rootDisk.flush();
			return;
		}
		this.cleanVolumeStop = await this.prepareVolumeStop().catch(() => false);
		this.kernel.stop({ reason: "daily running time exhausted" });
	}
	async fetch(request) {
		const url = new URL(request.url);
		const storage = this.ctx.storage;
		if (url.pathname === "/cold-import") return importDisk(this, await request.json());
		if (url.pathname.startsWith("/import/")) return importCheckpoint(storage, url.pathname, request);
		if (url.pathname.startsWith("/fork/")) {
			if (this.extraDisks?.length || !this.kernel || this.error || !this.kernel.exports?.kw_resume || this.system === "zircon")
				return new Response("running guest does not support a live checkpoint", { status: 409 });
			const child = this.env.SANDBOX.get(this.env.SANDBOX.idFromName(url.pathname.slice(6)));
			try {
				const identity = await request.json();
				const spec = await storage.get("spec");
				await forkSandbox(this.kernel, storage, child);
				const inherited = await child.fetch("http://child/inherit", { method: "POST",
					body: JSON.stringify({ guest: spec.guest ?? "alpine", seconds: spec.seconds, network: spec.network, ...identity }) });
				if (!inherited.ok) throw new Error("child configuration failed");
				return new Response(null, { status: 201 });
			} catch (error) { return new Response(String(error), { status: 409 }); }
		}
		const diskCopy = /^\/(capture-disk|fork-disk)\/([a-f0-9]{32})$/.exec(url.pathname);
		if (diskCopy && request.method === "POST") {
			const [, operation, target] = diskCopy;
			const action = (this.action ?? Promise.resolve()).then(async () => {
				// Await teardown when a stop response races with another request.
				if (this.kernel && !this.error) return new Response("stop the sandbox first", { status: 409 });
				if (this.finished) await this.finished;
				const source = await storage.get("spec");
				const capture = operation === "capture-disk";
				if (!source || this.env.WRITABLE_DISKS?.[source.instance] || (capture ? source.checkpoint : !source.checkpoint) ||
					this.env.CATALOG[source.guest]?.system === "zircon")
					return new Response("disk checkpoint unavailable", { status: 409 });
				const identity = await request.json();
				const child = this.env.SANDBOX.get(this.env.SANDBOX.idFromName(target));
				const spec = capture ? { guest: source.guest, checkpoint: true } :
					{ guest: source.guest, ...identity };
				await copyStoppedDisk(storage, child, spec);
				return new Response(null, { status: 201 });
			});
			this.action = action.then(() => {}, () => {});
			return action;
		}
		if (url.pathname === "/purge") {
			await storage.deleteAlarm();
			await storage.deleteAll();
			return new Response(null, { status: 204 });
		}
		if (url.pathname === "/inherit") {
			await storage.put("spec", await request.json());
			return new Response(null, { status: 204 });
		}
		if (["/claim","/stop","/restart","/start","/volume","/retire"].includes(url.pathname)) {
			const action = (this.action ?? Promise.resolve()).then(async () => {
				if (url.pathname === "/volume") {
					const body = await request.json();
					const spec = await storage.get("spec");
					if (spec?.instance !== body.instance || spec.owner !== body.key || this.env.WRITABLE_DISKS?.[spec.instance] ||
						(this.kernel && !this.error) || this.env.CATALOG[spec.guest]?.system === "zircon")
						return new Response("stop this sandbox first", {status:409});
					if (this.finished) await this.finished;
					if (body.action === "attach" && storage.sql.exec("SELECT 1 FROM sqlite_master WHERE name='checkpoint'").toArray().length)
						return new Response("boot the saved checkpoint first", {status:409});
					return this.volume(body.action, body);
				}
				if (url.pathname === "/claim") await storage.put("spec", await request.json());
				if (url.pathname === "/stop" || url.pathname === "/restart" || url.pathname === "/retire") {
					if (this.kernel && !this.error) {
						if (!await this.prepareVolumeStop().catch(() => false)) return new Response("could not release or sync attached disks", { status: 409 });
						this.cleanVolumeStop = true;
						this.kernel.stop();
						await this.finished;
					}
					if (url.pathname === "/retire") {
						if (this.finished) await this.finished;
						return this.env.VOLUMES === "1" ? this.volume("retire",{instance:(await storage.get("spec")).instance}) : new Response(null,{status:204});
					}
					if (url.pathname === "/stop") return new Response(null, { status: 204 });
				}
				return this.claim((await storage.get("spec")).seconds);
			});
			this.action = action.then(() => {}, () => {});
			return action;
		}
		if (url.pathname === "/status") {
			const lease = await this.ctx.storage.get("lease");
			const external = this.env.WRITABLE_DISKS?.[(await storage.get("spec"))?.instance];
			const remaining = lease && lease.day === Math.floor(Date.now() / 86400000)
				? Math.max(0, Math.ceil((lease.deadline - Date.now()) / 1000)) : (lease?.seconds ?? (await storage.get("spec"))?.seconds);
			const net = this.tunnel?.status();
			return Response.json({ network: net?.addresses?.length ? { hostname: net.name, ip: net.addresses[0].split("/")[0] } : null,
				mounted_disks: this.kernel && !this.error && this.disksReady ? this.managedMounts.map(m => m.disk) : [],
				state: this.kernel && !this.error ? (this.disksReady ? "running" : "starting") : "exited",
				jit: this.kernel?.jitStatsPerCpu(),
				can_share: !external && (!this.kernel || !!this.error) && storage.sql.exec("SELECT 1 FROM sqlite_master WHERE name='disk_meta'").toArray().length > 0, can_branch: !external && this.system !== "zircon" && !!this.kernel?.exports?.kw_resume && !this.error, disk_bytes: this.diskBytes ?? await storage.get("diskBytes"), remaining_seconds: remaining });
		}
		if (!this.kernel || this.error) return new Response(this.error || "kernel stopped", { status: 503 });
		if (this.disksReady === false && !url.pathname.endsWith("/logs")) return new Response("Waiting for managed disk mounts", {status:503});
		if (/\/(exec|files)$/.test(url.pathname)) return sdkOperation(this, request, url);
		if (url.pathname === "/monitor") return monitor(this);
		if (url.pathname === "/herder") return this.system === "linux" ? setupHerder(this) : new Response("Herder requires Linux", { status: 400 });
		if (url.pathname.endsWith("/logs")) {
			let offset = Number(url.searchParams.get("offset"));
			if (url.searchParams.get("run") !== String(this.run) || !Number.isSafeInteger(offset) || offset > this.offset)
				offset = this.offset - this.output.length;
			if (url.searchParams.has("follow") && offset === this.offset)
				await new Promise(resolve => setTimeout(resolve, 500));
			offset = Math.max(this.offset - this.output.length, offset);
			return new Response(this.output.slice(offset - (this.offset - this.output.length)), {
				headers: { "x-log-run": String(this.run), "x-log-offset": String(offset) }
			});
		}
		if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") return new Response(null, { status: 426 });
		if (url.pathname.endsWith("/herdr")) return herdrSocket(this, url);
		if (url.pathname.includes("/rex/")) {
			const op = url.pathname.split("/").pop();
			if (this.system === "linux") return rexSocket(this.ctx, this.host, op);
			if (["openbsd", "netbsd"].includes(this.system)) return new Response("SSH-only guest", { status: 400 });
			return guestSocket(this, url, null, op);
		}
		const tcp = /\/tcp\/(\d+)$/.exec(url.pathname);
		const port = tcp && Number(tcp[1]);
		if (tcp && (!port || port > 65535)) return new Response("invalid port", { status: 400 });
		if (this.system === "zircon" && !port) {
			const [client, socket] = Object.values(new WebSocketPair());
			socket.accept();
			socket.binaryType = "arraybuffer";
			this.serial.add(socket);
			if (this.output.length) socket.send(this.output);
			socket.addEventListener("message", ({ data }) => { if (typeof data !== "string") this.kernel.sendInput(new Uint8Array(data)); });
			socket.addEventListener("close", () => this.serial.delete(socket));
			return new Response(null, { status: 101, webSocket: client });
		}
		return guestSocket(this, url, port);
	}
}
