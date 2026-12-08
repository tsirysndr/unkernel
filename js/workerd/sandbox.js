// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import kernelModule from "kernel.wasm";
import { Kernel, bundledBoot } from "../core/kernel.ts";
import { SparseBase } from "../core/block.ts";
import { readKwsparse } from "../core/kwsparse.ts";
import { openSqliteDisk } from "./disk.ts";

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
		const { datadisk } = bundledBoot(kernelModule);
		const base = SparseBase.fromKwsparse(await readKwsparse(datadisk));
		base.identity = Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", datadisk)), b => b.toString(16).padStart(2, "0")).join("");
		const disk = await openSqliteDisk(this.ctx.storage, base);
		const image = new Uint8Array(this.env.ALPINE);
		const root = {
			size: image.length, readOnly: true,
			read(offset, views) {
				for (const view of views) {
					view.set(image.subarray(offset, offset + view.length));
					offset += view.length;
				}
			},
			write() { throw new Error("read-only root image"); }
		};
		this.kernel = new Kernel({ module: kernelModule, cpus: 1, memoryMiB: Number(this.env.MEMORY_MIB),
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
		this.ctx.waitUntil(this.kernel.boot().then(result => { this.error = result.reason; })
			.catch(error => { this.error = String(error); console.error(error.stack); })
			.finally(() => {
				for (const socket of this.clients) socket.close(1011, "kernel exited");
			}));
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
		if (url.pathname === "/claim") return this.claim(Number(url.searchParams.get("seconds")));
		if (url.pathname === "/status") {
			const lease = await this.ctx.storage.get("lease");
			const remaining = lease && lease.day === Math.floor(Date.now() / 86400000)
				? Math.max(0, Math.ceil((lease.deadline - Date.now()) / 1000)) : lease?.seconds;
			return Response.json({ state: this.kernel && !this.error ? "running" : "stopped", remaining_seconds: remaining });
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
