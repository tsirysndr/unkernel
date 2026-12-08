// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import kernelModule from "kernel.wasm";
import { Kernel, bundledBoot } from "../core/kernel.ts";
import { BaseDisk, SparseBase } from "../core/block.ts";
import { readKwsparse } from "../core/kwsparse.ts";
import { openSqliteDisk } from "./disk.ts";

import { VsockHost } from "../core/vsock.ts";
import { watchDefaultUser } from "../core/tty.ts";
import { forkSandbox, importCheckpoint, readCheckpoint } from "./branch.js";
import { spawnCpu, workerdClock } from "./cpu.js";
import { guestNetwork } from "./network.js";
import { rexSocket } from "./rex.js";

export class Sandbox {
	constructor(ctx, env) {
		this.ctx = ctx;
		this.env = env;
		this.clients = new Set();
		this.output = new Uint8Array();
		this.offset = 0;
		this.run = Date.now();
	}
	async start() {
		const { datadisk, cmdline } = bundledBoot(kernelModule);
		const base = SparseBase.fromKwsparse(await readKwsparse(datadisk));
		base.identity = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", datadisk)), b => b.toString(16).padStart(2, "0")).join("");
		const disk = await openSqliteDisk(this.ctx.storage, base);
		const image = new Uint8Array(this.env.ALPINE);
		const root = new BaseDisk({ size: image.length, identity: Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", image)), b => b.toString(16).padStart(2,"0")).join(""),
			read: (offset, length) => image.subarray(offset, offset + length) });
		const restore = readCheckpoint(this.ctx.storage.sql);
		this.diskBytes = disk.size;
		this.host = new VsockHost({ send: packet => this.kernel.vsock.deliver(packet) });
		watchDefaultUser(this.host, console.error);
		const spec = await this.ctx.storage.get("spec");
		this.net = spec.network ? await guestNetwork(this, spec) : undefined;
		// workerd forbids blocking Atomics.wait on the service isolate. Use the
		// kernel's spinning lock path and keep idle waits on the host event loop.
		const cpus = Number(this.env.CPUS);
		const clock = cpus > 1 ? workerdClock() : undefined;
		this.kernel = new Kernel({ pollSharedMemory: cpus > 1, monotonicNow: clock?.now,
			cmdline: cpus > 1 ? [cmdline, "kw_spin_us=0"].filter(Boolean).join(" ") : cmdline,
			net: this.net, module: kernelModule, restore, vsock: true,
			onVsockPacket: packet => this.host.receive(packet), onVsockInit: (cid, max) => this.host.deviceReady(cid, max), cpus, spawnCpu: this.env.CPU && (init => spawnCpu(this.env.CPU, init, clock)), memoryMiB: Number(this.env.MEMORY_MIB),
			onStage: stage => { if (stage === "start" && restore) this.ctx.storage.sql.exec("DROP TABLE IF EXISTS checkpoint"); },
			disks: [root, disk], jit: false, write: bytes => {
				this.offset += bytes.length;
				const tail = bytes.subarray(-32768);
				const previous = this.output.subarray(Math.max(0, this.output.length + tail.length - 32768));
				this.output = new Uint8Array(previous.length + tail.length);
				this.output.set(previous);
				this.output.set(tail, previous.length);
				for (const socket of this.clients) {
					try { socket.send(bytes); } catch { this.clients.delete(socket); }
				}
			} });
		this.finished = this.kernel.boot().then(result => { this.error = result.reason; })
			.catch(error => { this.error = String(error); console.error(error.stack); })
			.finally(() => {
				this.enrollment?.abort();
				this.net?.close();
				if (this.tunnel) { this.ctx.waitUntil(this.tunnel.close()); this.tunnel = undefined; }
				this.host.shutdown();
				for (const socket of this.clients) socket.close(1011, "kernel exited");
			});
		this.ctx.waitUntil(this.finished);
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
		await this.ctx.storage.setAlarm(Math.min(lease.deadline, (day + 1) * 86400000));
		if (this.error) {
			this.starting = undefined;
			this.error = undefined;
			this.output = new Uint8Array();
			this.offset = 0;
			this.run = now;
		}
		await (this.starting ??= this.start().catch(error => { this.error = String(error); throw error; }));
		return Response.json({ started: true });
	}
	async alarm() {
		const lease = await this.ctx.storage.get("lease");
		if (!lease || !this.kernel || this.error) return;
		if (Math.floor(Date.now() / 86400000) > lease.day) {
			await this.claim(lease.seconds);
			return;
		}
		await this.kernel.requestSync().catch(() => false);
		this.kernel.stop({ reason: "daily running time exhausted" });
	}
	async fetch(request) {
		const url = new URL(request.url);
		const storage = this.ctx.storage;
		if (url.pathname.startsWith("/import/")) return importCheckpoint(storage, url.pathname, request);
		if (url.pathname.startsWith("/fork/")) {
			if (!this.kernel || this.error) return new Response("parent stopped", { status: 409 });
			const child = this.env.SANDBOX.get(this.env.SANDBOX.idFromName(url.pathname.slice(6)));
			try {
				const identity = await request.json();
				const spec = await storage.get("spec");
				await forkSandbox(this.kernel, storage, child);
				const inherited = await child.fetch("http://child/inherit", { method: "POST",
					body: JSON.stringify({ seconds: spec.seconds, network: spec.network, ...identity }) });
				if (!inherited.ok) throw new Error("child configuration failed");
				return new Response(null, { status: 201 });
			} catch (error) { return new Response(String(error), { status: 409 }); }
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
		if (["/claim","/stop","/restart","/start"].includes(url.pathname)) {
			const action = (this.action ?? Promise.resolve()).then(async () => {
				if (url.pathname === "/claim") await storage.put("spec", await request.json());
				if (url.pathname === "/stop" || url.pathname === "/restart") {
					if (this.kernel && !this.error) {
						if (!await this.kernel.requestSync()) return new Response("disk sync timed out", { status: 409 });
						this.kernel.stop();
						await this.finished;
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
			const remaining = lease && lease.day === Math.floor(Date.now() / 86400000)
				? Math.max(0, Math.ceil((lease.deadline - Date.now()) / 1000)) : (lease?.seconds ?? (await storage.get("spec"))?.seconds);
			const net = this.tunnel?.status();
			return Response.json({ network: net?.addresses?.length ? { hostname: net.name, ip: net.addresses[0].split("/")[0] } : null,
				state: this.kernel && !this.error ? "running" : "exited", can_branch: !!this.kernel?.exports?.kw_resume && !this.error, disk_bytes: this.diskBytes, remaining_seconds: remaining });
		}
		if (!this.kernel || this.error) return new Response(this.error || "kernel stopped", { status: 503 });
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
		if (url.pathname.includes("/rex/")) return rexSocket(this.ctx, this.host, url.pathname.split("/").pop());
		this.kernel.setConsoleSize(Number(url.searchParams.get("cols")), Number(url.searchParams.get("rows")));
		const [client, socket] = Object.values(new WebSocketPair());
		socket.binaryType = "arraybuffer";
		socket.accept();
		this.clients.add(socket);
		socket.send(this.output.length ? this.output : new TextEncoder().encode("Booting Alpine…\r\n"));
		socket.addEventListener("close", () => this.clients.delete(socket));
		socket.addEventListener("error", () => this.clients.delete(socket));
		socket.addEventListener("message", ({ data }) => {
			if (typeof data !== "string") this.kernel.sendInput(new Uint8Array(data));
			else {
				try {
					const { cols, rows } = JSON.parse(data);
					if (Number.isInteger(cols) && cols > 0 && Number.isInteger(rows) && rows > 0) this.kernel.setConsoleSize(cols, rows);
				} catch {}
			}
		});
		return new Response(null, { status: 101, webSocket: client });
	}
}
