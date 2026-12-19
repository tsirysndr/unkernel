// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { F_FLUSH, FlushTracker, scatter } from "../core/block.ts";

const magic = new TextEncoder().encode("UKDISK01");
const maxRequest = 1024 * 1024;
const errors = ["", "access denied", "invalid request", "backend I/O failed", "writer already attached"];

function check(status) {
	if (status) throw new Error("remote disk: " + (errors[status] ?? "invalid status"));
}

// One ordered stream per attachment. A failed request poisons the connection:
// replaying a write after losing its acknowledgement would be ambiguous.
export class RemoteDisk {
	static async open(network, uri, writable = false, token) {
		const socket = network.connect(uri.slice("ukdisk://".length));
		socket.closed.catch(() => {});
		const disk = new RemoteDisk(socket);
		await disk.enqueue(async () => {
			if (token) await disk.writer.write(new TextEncoder().encode(token));
			await disk.writer.write(Uint8Array.of(...magic, Number(writable)));
			const reply = await disk.receive(17);
			if (!magic.every((value, index) => reply[index] === value)) throw Error("invalid remote disk greeting");
			check(reply[8]);
			disk.size = Number(new DataView(reply.buffer, reply.byteOffset).getBigUint64(9));
			if (!Number.isSafeInteger(disk.size) || disk.size <= 0 || disk.size % 512)
				throw Error("invalid remote disk size");
		});
		return disk;
	}
	constructor(socket) {
		this.socket = socket;
		this.writer = socket.writable.getWriter();
		this.reader = socket.readable.getReader();
		this.buffer = new Uint8Array();
		this.tail = Promise.resolve();
		this.barrier = this.tail;
		this.readSlots = [];
		this.responses = this.tail;
	}
	close() {
		return this.closing ??= this.socket.close().catch(() => {});
	}
	enqueue(operation, read = false) {
		const ready = read ? Promise.all([this.barrier, this.readSlots.length === 4 ? this.readSlots.shift() : undefined]) : this.tail;
		const pending = ready.then(async () => {
			if (this.closing) throw Error("remote disk connection closed");
			let timer;
			try {
				return await Promise.race([operation(), new Promise((_, reject) => {
					timer = setTimeout(() => reject(Error("remote disk request timed out")), 30000);
				})]);
			} catch (error) {
				void this.close();
				throw error;
			} finally {
				clearTimeout(timer);
			}
		});
		const settled = pending.catch(() => {});
		if (read) {
			this.readSlots.push(settled);
			this.tail = Promise.all([this.tail, settled]).then(() => {});
		} else {
			this.tail = this.barrier = settled;
			this.readSlots = [];
		}
		return pending;
	}
	async receive(length) {
		const data = new Uint8Array(length);
		let offset = 0;
		while (offset < length) {
			if (!this.buffer.length) {
				const chunk = await this.reader.read();
				if (chunk.done) throw Error("incomplete remote disk response");
				this.buffer = chunk.value;
			}
			const count = Math.min(length - offset, this.buffer.length);
			data.set(this.buffer.subarray(0, count), offset);
			this.buffer = this.buffer.subarray(count);
			offset += count;
		}
		return data;
	}
	async request(op, offset, length, payload) {
		const frame = new Uint8Array(13 + (payload?.length ?? 0));
		frame[0] = op;
		const header = new DataView(frame.buffer);
		header.setBigUint64(1, BigInt(offset));
		header.setUint32(9, length);
		if (payload) frame.set(payload, 13);
		const reply = Promise.all([this.responses, this.writer.write(frame)]).then(async () => {
			if (this.closing) throw Error("remote disk connection closed");
			check((await this.receive(1))[0]);
			if (op === 1) return this.receive(length);
		});
		this.responses = reply.catch(() => { void this.close(); });
		return reply;
	}
	transfer(op, off, len, payload) {
		if (!Number.isSafeInteger(off) || off < 0 || !Number.isSafeInteger(len) || len < 0 || off > this.size - len)
			throw RangeError("remote disk request out of bounds");
		return this.enqueue(async () => {
			const result = op === 1 ? new Uint8Array(len) : undefined;
			for (let i = 0; i < len; i += maxRequest) {
				const n = Math.min(len - i, maxRequest);
				const bytes = await this.request(op, off + i, n, payload?.subarray(i, i + n));
				if (result) result.set(bytes, i);
			}
			return result;
		}, op === 1);
	}
	read(off, len) { return this.transfer(1, off, len); }
	asWritableDevice() {
		const tracker = new FlushTracker();
		return {
			size: this.size, persistent: true, flags: F_FLUSH,
			get flushSeq() { return tracker.flushSeq; },
			whenFlushed: after => tracker.whenFlushed(after),
			read: async (off, views) => scatter(views, await this.read(off, views.reduce((n, v) => n + v.length, 0))),
			write: (off, views) => {
				const bytes = new Uint8Array(views.reduce((n, v) => n + v.length, 0));
				let index = 0;
				for (const view of views) { bytes.set(view, index); index += view.length; }
				return this.transfer(2, off, bytes.length, bytes);
			},
			flush: () => {
				const seq = tracker.begin();
				return this.enqueue(() => this.request(3, 0, 0)).then(() => tracker.done(seq));
			},
		};
	}
}
