// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
//
// A read cache for one remote volume, in the memory of the compute node that
// relays its guest's I/O. The guest is the volume's single writer, so a chunk
// fetched from the provider stays valid until this relay writes to it, and
// a program the guest ran once starts from memory the next time, even after
// the guest rebooted. Sequential reads also fetch ahead, which fills the
// stream's small request window instead of waiting one round trip per read.

export class ReadCache {
	/**
	 * @param {number} size volume size in bytes
	 * @param {number} chunk fetch and cache unit, the stream's maximum read
	 * @param {number} limit cached bytes at most
	 */
	constructor(size, chunk, limit) {
		this.size = size;
		this.chunk = chunk;
		this.limit = limit;
		this.chunks = new Map(); // index -> Buffer, in LRU order (oldest first)
		this.pending = new Map(); // index -> Promise<Buffer>
		this.bytes = 0;
		this.writes = 0; // bumped on every write, so a fetch that raced one is not kept
		this.next = 0; // chunk index after the last demand read
		this.ahead = 0; // chunk index up to which readahead was issued
		this.window = 1; // chunks to fetch ahead on the next sequential read
		this.hits = 0;
		this.misses = 0;
	}

	get count() {
		return Math.ceil(this.size / this.chunk);
	}

	length(index) {
		return Math.min(this.chunk, this.size - index * this.chunk);
	}

	get(index) {
		const data = this.chunks.get(index);
		if (data) {
			// Refresh LRU position.
			this.chunks.delete(index);
			this.chunks.set(index, data);
		}
		return data;
	}

	set(index, data) {
		if (this.limit <= 0 || data.length !== this.length(index)) return;
		const previous = this.chunks.get(index);
		if (previous) this.bytes -= previous.length;
		this.chunks.delete(index);
		this.chunks.set(index, data);
		this.bytes += data.length;
		while (this.bytes > this.limit && this.chunks.size) {
			const [oldest, buffer] = this.chunks.entries().next().value;
			this.chunks.delete(oldest);
			this.bytes -= buffer.length;
		}
	}

	/** New fetches a read of [start, start + total) needs, up to `max`. */
	missing(start, total, max) {
		const first = Math.floor(start / this.chunk);
		const last = Math.floor((start + total - 1) / this.chunk);
		let count = 0;
		for (let index = first; index <= last && count < max; index++)
			if (!this.chunks.has(index) && !this.pending.has(index)) count++;
		return count;
	}

	/** Fetch one chunk through `request`, sharing an in-flight fetch. */
	fetch(index, request) {
		const cached = this.get(index);
		if (cached) {
			this.hits++;
			return Promise.resolve(cached);
		}
		const inflight = this.pending.get(index);
		if (inflight) return inflight;
		this.misses++;
		const generation = this.writes;
		const promise = request(index * this.chunk, this.length(index))
			.then((data) => {
				if (this.writes === generation) this.set(index, data);
				return data;
			})
			.finally(() => this.pending.delete(index));
		this.pending.set(index, promise);
		return promise;
	}

	/**
	 * The bytes of [start, start + total): cached chunks, in-flight fetches
	 * and new fetches, as one Buffer. `request(offset, length)` reads from
	 * the provider; at most `concurrency` of its calls are outstanding.
	 */
	async read(start, total, request, concurrency = Infinity) {
		const first = Math.floor(start / this.chunk);
		const last = Math.floor((start + total - 1) / this.chunk);
		const chunks = [];
		// At most `concurrency` new fetches at a time: the stream's window.
		for (let index = first; index <= last; ) {
			const parts = [];
			let fetched = 0;
			while (index <= last && fetched < concurrency) {
				if (!this.chunks.has(index)) fetched++;
				parts.push(this.fetch(index++, request));
			}
			chunks.push(...(await Promise.all(parts)));
		}
		const data = chunks.length === 1 ? chunks[0] : Buffer.concat(chunks);
		const offset = start - first * this.chunk;
		return data.subarray(offset, offset + total);
	}

	/**
	 * Chunk indexes worth fetching ahead after a read of [start, start+total),
	 * growing from one chunk to `max` while reads stay sequential. Already
	 * cached or in-flight chunks are skipped.
	 */
	readahead(start, total, max) {
		const first = Math.floor(start / this.chunk);
		const end = Math.floor((start + total - 1) / this.chunk) + 1;
		const sequential = first === this.next || (first > this.next && first < this.ahead);
		this.next = end;
		if (!sequential) {
			this.window = 1;
			this.ahead = end;
			return [];
		}
		this.window = Math.min(this.window * 2, max);
		const from = Math.max(this.ahead, end);
		const to = Math.min(end + this.window, this.count);
		this.ahead = Math.max(this.ahead, to);
		const indexes = [];
		for (let index = from; index < to; index++)
			if (!this.chunks.has(index) && !this.pending.has(index)) indexes.push(index);
		return indexes;
	}

	/** A write by the single writer: update what is cached, drop racing fetches. */
	patch(start, data) {
		this.writes++;
		const first = Math.floor(start / this.chunk);
		const last = Math.floor((start + data.length - 1) / this.chunk);
		for (let index = first; index <= last; index++) {
			const cached = this.chunks.get(index);
			if (!cached) continue;
			const base = index * this.chunk;
			const from = Math.max(start, base);
			const to = Math.min(start + data.length, base + cached.length);
			data.copy(cached, from - base, from - start, to - start);
		}
	}

	clear() {
		this.chunks.clear();
		this.bytes = 0;
		this.next = this.ahead = 0;
		this.window = 1;
	}
}
