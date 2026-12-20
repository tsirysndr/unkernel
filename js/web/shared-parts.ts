// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { DISK_SEGMENT_BYTES as PART } from "../core/disk-segments.ts";

/** Runs contain target offset, source offset and identical byte count. */
export interface SharedDiskSource { url: string; size: number; runs: number[][] }
type Reference = [at: number, name: string, url: string, from: number, length: number];
const HEADER = "x-unkernel-part-references";
export const DELTA = "?shared=v1";
const RETAINED = "unkernel-readonly-retained-v1";
const GC_LOCK = RETAINED + "/gc";
const prefix = "unkernel-readonly-image-v1:";

export async function withSharedParts<T>(mode: LockMode, run: () => Promise<T>): Promise<T> {
	const locks = globalThis.navigator?.locks;
	return locks ? locks.request(GC_LOCK, { mode }, run) : run();
}
// A response from CacheStorage can depend on the very disk entry being moved.
// Keep one part in memory until the write commits, including across a stale handle retry.
export async function putImagePart(store: CacheStorage, name: string, key: string | Request, source: Response) {
	const bytes = await source.arrayBuffer();
	const write = async () => (await store.open(name)).put(key, new Response(bytes, { headers: source.headers }));
	try {
		await write();
	} catch (error) {
		if (!(error instanceof Error) || (error.name !== "NotFoundError" && !/entry was not found/i.test(error.message))) throw error;
		await write();
	}
}
function references(res: Response): Reference[] { return JSON.parse(res.headers.get(HEADER) ?? "[]"); }

async function donorSlice(store: CacheStorage, ref: Reference, start: number, end: number, loaded: Map<string, Blob>) {
	const [at, name, url, from, count] = ref;
	let blob = loaded.get(url);
	if (!blob) {
		const source = await store.match(url, { cacheName: name }) ?? await store.match(url, { cacheName: RETAINED });
		if (!source) return;
		blob = await source.blob();
		loaded.set(url, blob);
	}
	if (from + count <= blob.size) return blob.slice(from + start - at, from + end - at);
}

/** A boot read can hit a sibling's full part even before the image saver starts. */
export async function readBorrowedRange(store: CacheStorage, refs: Reference[], start: number, end: number) {
	const loaded = new Map<string, Blob>();
	let pos = start;
	const blobs: Blob[] = [];
	for (const ref of refs) {
		if (ref[0] > pos) break;
		const next = Math.min(ref[0] + ref[4], end);
		if (next <= pos) continue;
		const blob = await donorSlice(store, ref, pos, next, loaded);
		if (!blob) return;
		blobs.push(blob);
		pos = next;
		if (pos === end) return new Blob(blobs);
	}
}

export async function restorePart(delta: Response, store: CacheStorage, length: number, start = 0, end = length): Promise<Blob | undefined> {
	const loaded = new Map<string, Blob>();
	const literal = await delta.blob(), blobs: Blob[] = [];
	let pos = 0, consumed = 0;
	function gap(until: number) {
		const lo = Math.max(start, pos), hi = Math.min(end, until);
		if (hi > lo) blobs.push(literal.slice(consumed + lo - pos, consumed + hi - pos));
		consumed += until - pos;
	}
	for (const ref of references(delta)) {
		const [at, , , , count] = ref;
		gap(at);
		const lo = Math.max(start, at), hi = Math.min(end, at + count);
		if (hi > lo) {
			const blob = await donorSlice(store, ref, lo, hi, loaded);
			if (!blob) return;
			blobs.push(blob);
		}
		pos = at + count;
	}
	gap(length);
	const result = new Blob(blobs);
	if (result.size === end - start && consumed === literal.size) return result;
}

export async function donorInventory(sources: SharedDiskSource[], store: CacheStorage) {
	const keys = new Map<string, Set<string>>();
	for (const name of sources.map(s => prefix + s.url + ":" + s.size).concat(RETAINED)) {
		if (await store.has(name)) keys.set(name, new Set((await (await store.open(name)).keys()).map(r => r.url)));
	}
	return keys;
}
export function borrowedRanges(sources: SharedDiskSource[], index: number, length: number, keys: Map<string, Set<string>>) {
	const start = index * PART, end = start + length;
	const candidates: Reference[] = [];
	for (const source of sources) {
		const name = prefix + source.url + ":" + source.size;
		for (const run of source.runs) {
			const at = run[0]!, from = run[1]!, count = run[2]!;
			if (at >= end) break;
			for (let pos = Math.max(at, start); pos < Math.min(end, at + count);) {
				const offset = from + pos - at, part = Math.floor(offset / PART);
				const n = Math.min(end - pos, at + count - pos, PART - offset % PART);
				candidates.push([pos - start, name, source.url + ".parts/" + part + ".bin", offset % PART, n]);
				pos += n;
			}
		}
	}
	candidates.sort((a,b) => a[0] - b[0] || b[4] - a[4]);
	const refs: Reference[] = [];
	let covered = 0;
	for (const [at, name, url, offset, size] of candidates) {
		if (at + size <= covered || (!keys.get(name)?.has(url) && !keys.get(RETAINED)?.has(url))) continue;
		const skip = Math.max(0, covered - at);
		refs.push([at + skip, name, url, offset + skip, size - skip]);
		covered = at + size;
	}
	return refs;
}

export function packLocalPart(blob: Blob, refs: Reference[]) {
	const literals: Blob[] = [];
	let pos = 0;
	for (const [at, , , , count] of refs) {
		if (pos < at) literals.push(blob.slice(pos, at));
		pos = at + count;
	}
	if (pos < blob.size) literals.push(blob.slice(pos));
	return new Response(new Blob(literals), {headers: {[HEADER]: JSON.stringify(refs)}});
}

export async function packPart(url: string, refs: Reference[], length: number, transport: typeof fetch, init: RequestInit) {
	const gaps: Blob[] = [];
	let pos = 0;
	const spans: [number, number][] = refs.map(r => [r[0], r[4]]);
	spans.push([length, 0]);
	for (const [at, count] of spans) {
		if (at > pos) {
			const headers = new Headers(init.headers);
			headers.set("range", `bytes=${pos}-${at-1}`);
			const res = await transport(url, {...init, headers, credentials: "omit"});
			if (res.status === 200 && Number(res.headers.get("content-length")) === length) {
				// Some CDN paths ignore Range. Use it to extract all the literals in one pass.
				const blob = await res.blob();
				if (blob.size !== length) throw Error("Incomplete disk part");
				return packLocalPart(blob, refs);
			}
			if (res.status !== 206 || res.headers.get("content-range") !== `bytes ${pos}-${at-1}/${length}`) {
				await res.body?.cancel();
				throw Error("Invalid CDN response for shared disk range");
			}
			const blob = await res.blob();
			if (blob.size !== at-pos) throw Error("Incomplete shared disk range");
			gaps.push(blob);
		}
		pos = at + count;
	}
	return new Response(new Blob(gaps), { headers: { [HEADER]: JSON.stringify(refs) } });
}

/** Browser eviction or a cache deletion from an older tab can invalidate a reference. */
export async function hasDonors(record: Response, store: CacheStorage, listings: Map<string, Set<string>>) {
	for (const [, name, url] of references(record)) {
		let found = false;
		for (const source of [name, RETAINED]) {
			if (!listings.has(source)) {
				const keys = await store.has(source) ? await (await store.open(source)).keys() : [];
				listings.set(source, new Set(keys.map(key => key.url)));
			}
			if (listings.get(source)!.has(url)) { found = true; break; }
		}
		if (!found) return false;
	}
	return true;
}

export async function referencedParts(store: CacheStorage, excluding?: string) {
	const needed = new Set<string>();
	for (const other of await store.keys()) {
		if (other === excluding || !other.startsWith(prefix)) continue;
		const cache = await store.open(other);
		for (const key of await cache.keys()) {
			if (!key.url.endsWith(DELTA)) continue;
			const record = await cache.match(key);
			if (record) for (const ref of references(record)) needed.add(ref[2]);
		}
	}
	return needed;
}

/** Keep concrete parts still referenced by other disks, then collect unreferenced retained parts. */
export async function removeImageCache(name: string, store = caches) {
	if (!name.startsWith(prefix)) throw Error("Expected a read-only image cache");
	await withSharedParts("exclusive", async () => {
		const needed = await referencedParts(store, name);
		const retained = await store.open(RETAINED);
		if (await store.has(name)) {
			const removed = await store.open(name);
			for (const key of await removed.keys()) {
				if (!needed.has(key.url) || await retained.match(key)) continue;
				const source = await removed.match(key);
				if (source) await putImagePart(store, RETAINED, key, source);
			}
			await store.delete(name);
		}
		for (const key of await retained.keys()) if (!needed.has(key.url)) await retained.delete(key);
		if (!(await retained.keys()).length) await store.delete(RETAINED);
	});
}
