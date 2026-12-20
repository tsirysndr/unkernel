// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { DISK_SEGMENT_BYTES as PART } from "../core/disk-segments.ts";

import { borrowedRanges, donorInventory, DELTA, hasDonors, packLocalPart, packPart, putImagePart, readBorrowedRange, referencedParts, restorePart, withSharedParts, type SharedDiskSource } from "./shared-parts.ts";

export interface CacheImage { url: string; size: number; sharedSources?: SharedDiskSource[] }
export function imageCacheName(image: CacheImage): string {
	const url = new URL(image.url);
	if (url.protocol !== "https:" || url.username || url.password || url.search || url.hash ||
		!/^\/distros\/[a-z0-9-]+-[a-f0-9]{16}\.(erofs|img|ext4)$/.test(url.pathname) ||
		!Number.isSafeInteger(image.size) || image.size <= 0) throw new Error("Expected a versioned public disk image");
	return "unkernel-readonly-image-v1:" + url.href + ":" + image.size;
}
/** Older releases of this distro share its CDN origin, path prefix and image format. */
export async function olderImageCaches(image: CacheImage, store = caches) {
	const current = imageCacheName(image);
	const prefix = image.url.slice(0, image.url.lastIndexOf("-") + 1);
	const format = image.url.slice(image.url.lastIndexOf(".") + 1);
	const stem = "unkernel-readonly-image-v1:" + prefix;
	return (await store.keys()).filter(key => key !== current && key.startsWith(stem) &&
		new RegExp("^[a-f0-9]{16}\\." + format + ":[0-9]+$").test(key.slice(stem.length)));
}
const partUrl = (image: CacheImage, i: number) => image.url + ".parts/" + i + ".bin";
const partLength = (image: CacheImage, i: number) => Math.min(PART, image.size - i * PART);

// A fetch may resolve at the headers and still lose the connection mid-body.
// Keep retries below the cache layer so only complete parts can be published.
function retryPartDownloads(transport: typeof fetch): typeof fetch {
	return async (input, init) => {
		const signal = init?.signal;
		for (let attempt = 0; ; attempt++) {
			signal?.throwIfAborted();
			try {
				const res = await transport(input, init);
				if (res.status === 200 || res.status === 206) {
					const body = await res.blob();
					return new Response(body, { status: res.status, headers: res.headers });
				}
				if (attempt === 3 || ![408, 502, 503, 504].includes(res.status)) return res;
				await res.body?.cancel();
			} catch (error) {
				signal?.throwIfAborted();
				if (attempt === 3 || !(error instanceof TypeError || (error instanceof DOMException && error.name === "NetworkError"))) throw error;
			}
			await new Promise<void>((resolve, reject) => {
				const delay = (navigator.onLine === false ? 2000 : 350) * 2 ** attempt;
				const timer = setTimeout(done, delay + Math.random() * 250);
				function done() {
					signal?.removeEventListener("abort", abort);
					resolve();
				}
				function abort() {
					clearTimeout(timer);
					reject(signal?.reason);
				}
				signal?.addEventListener("abort", abort, { once: true });
				if (signal?.aborted) abort();
			});
		}
	};
}

async function inventory(image: CacheImage, store: CacheStorage) {
	const name = imageCacheName(image);
	const saved = new Set((await store.has(name) ? await (await store.open(name)).keys() : []).map(r => r.url));
	const missing: number[] = [];
	const listings = new Map<string, Set<string>>();
	let bytes = 0;
	for (let i = 0; i < Math.ceil(image.size / PART); i++) {
		const url = partUrl(image, i);
		const delta = !saved.has(url) && saved.has(url + DELTA) ? await store.match(url + DELTA, { cacheName: name }) : undefined;
		if (saved.has(url) || (delta && await hasDonors(delta, store, listings))) bytes += partLength(image, i);
		else missing.push(i);
	}
	return { bytes, missing };
}
export async function cachedImageBytes(image: CacheImage, store = caches) {
	return (await inventory(image, store)).bytes;
}

/** Additional payload bytes needed after reusing complete, locally cached donor parts. */
export async function imageDownloadBytes(image: CacheImage, store = caches) {
	const { missing } = await inventory(image, store);
	const sources = image.sharedSources ?? [];
	const donors = sources.length ? await donorInventory(sources, store) : new Map<string, Set<string>>();
	return missing.reduce((total, i) => {
		const length = partLength(image, i);
		const refs = borrowedRanges(sources, i, length, donors);
		return total + length - refs.reduce((n, r) => n + r[4], 0);
	}, 0);
}

/** Convert old full copies to references without downloading or disrupting offline readers. */
export async function compactImage(image: CacheImage, signal: AbortSignal, store = caches) {
	const sources = image.sharedSources;
	const name = imageCacheName(image);
	if (!sources?.length || !await store.has(name)) return;
	await withSharedParts("exclusive", async () => {
		const donors = await donorInventory(sources, store);
		if (!donors.size) return;
		const needed = await referencedParts(store);
		const cache = await store.open(name);
		for (const key of await cache.keys()) {
			signal.throwIfAborted();
			const i = Number(key.url.slice((image.url + ".parts/").length, -4));
			if (!Number.isSafeInteger(i) || key.url !== partUrl(image, i) || needed.has(key.url)) continue;
			const length = partLength(image, i);
			const refs = borrowedRanges(sources, i, length, donors);
			if (!refs.length) continue;
			const full = await cache.match(key);
			if (!full) continue;
			const blob = await full.blob();
			if (blob.size !== length) continue;
			await putImagePart(store, name, key.url + DELTA, packLocalPart(blob, refs));
			await cache.delete(key);
		}
	});
}

// Both the foreground disk reader and the background saver can request a part.
// Recheck storage inside its lock so the winner publishes before waiters read it.
async function fillPart(image: CacheImage, i: number, store: CacheStorage, transport: typeof fetch, init: RequestInit, knownDonors?: Map<string, Set<string>>) {
	const name = imageCacheName(image), url = partUrl(image, i), length = partLength(image, i);
	const fill = () => withSharedParts("shared", async () => {
		const existing = await store.match(url, { cacheName: name });
		if (existing) return existing;
		const cache = await store.open(name);
		const prior = await store.match(url + DELTA, { cacheName: name });
		if (prior) {
			const blob = await restorePart(prior, store, length);
			if (blob) return new Response(blob);
		}
		if (image.sharedSources?.length) {
			const refs = borrowedRanges(image.sharedSources, i, length, knownDonors ?? await donorInventory(image.sharedSources, store));
			if (refs.length) {
				const delta = await packPart(url, refs, length, transport, init);
				init.signal?.throwIfAborted();
				// Background saves need only a reference check; never reassemble a
				// whole donor part just to throw its bytes away.
				if (knownDonors && await hasDonors(delta, store, new Map())) {
					await putImagePart(store, name, url + DELTA, delta);
					return new Response();
				}
				const blob = await restorePart(delta.clone(), store, length);
				if (blob) {
					await putImagePart(store, name, url + DELTA, delta);
					return new Response(blob);
				}
			}
		}
		const res = await transport(url, { ...init, credentials: "omit", cache: "default" });
		if (res.status !== 200 || Number(res.headers.get("content-length")) !== length) {
			await res.body?.cancel();
			throw new Error("Incomplete CDN response for disk part " + (i + 1));
		}
		const blob = await res.blob();
		if (blob.size !== length) throw new Error("Incomplete disk part " + (i + 1));
		init.signal?.throwIfAborted();
		const saved = new Response(blob, { headers: { "content-length": String(length) } });
		await putImagePart(store, name, url, saved.clone());
		if (prior) await cache.delete(url + DELTA);
		return saved;
	});
	const locks = globalThis.navigator?.locks;
	return locks ? locks.request(name + "/" + i, { signal: init.signal ?? undefined }, fill) : fill();
}
/** Caller serializes writes and removal across tabs with a per-image Web Lock. */
export async function saveImage(image: CacheImage, signal: AbortSignal, progress: (n: number) => void, store = caches, transport = fetch, priority: "background" | "normal" = "normal") {
	transport = retryPartDownloads(transport);
	let { bytes, missing } = await inventory(image, store);
	progress(bytes);
	if (!missing.length) return;
	const donors = image.sharedSources?.length ? await donorInventory(image.sharedSources, store) : undefined;
	const stop = new AbortController();
	const cancel = AbortSignal.any([signal, stop.signal]);
	let next = 0;
	async function download() {
		while (next < missing.length) {
			cancel.throwIfAborted();
			const i = missing[next++]!, length = partLength(image, i);
			await fillPart(image, i, store, transport, { signal: cancel, priority: priority === "background" ? "low" : "auto" }, donors);
			bytes += length;
			progress(bytes);
		}
	}
	const run = async () => {
		const tasks = Array.from({ length: Math.min(priority === "background" ? 1 : 3, missing.length) }, download);
		try { await Promise.all(tasks); }
		finally { stop.abort(); await Promise.allSettled(tasks); }
	};
	const locks = globalThis.navigator?.locks;
	if (locks) await locks.request(imageCacheName(image) + "/filling", { signal }, run);
	else await run();
}

function rangeResponse(blob: Blob, start: number, end: number, length: number) {
	return new Response(blob, {status: 206, headers: {
		"content-length": String(blob.size), "content-range": `bytes ${start}-${end}/${length}`,
	}});
}

/** Reuse a saved part for any range. An evicted or unreadable part falls back to the CDN. */
export function savedPartFetch(image: CacheImage, transport: typeof fetch, store?: CacheStorage): typeof fetch {
	let cacheName: string;
	let donors: ReturnType<typeof donorInventory> | undefined;
	let refreshed = 0;
	try { cacheName = imageCacheName(image); } catch { return transport; }
	transport = retryPartDownloads(transport);
	return async (input, init) => {
		const url = String(input);
		const range = /^bytes=(\d+)-(\d+)$/.exec(new Headers(init?.headers).get("range") ?? "");
		if (range && url.startsWith(image.url + ".parts/") && init?.cache !== "reload" && init?.cache !== "no-store") {
			try {
				const storage = store ?? globalThis.caches;
				let res = await storage?.match(url, { cacheName });
				const i = Number(url.slice(image.url.length + ".parts/".length, -4));
				const start = Number(range[1]), end = Number(range[2]);
				const valid = Number.isSafeInteger(i) && i >= 0 && partUrl(image, i) === url && start <= end && end < partLength(image, i);
				if (!res && storage && valid) {
					const delta = await storage.match(url + DELTA, { cacheName });
					if (delta) {
						const length = partLength(image, i);
						const blob = await restorePart(delta, storage, length, start, end + 1);
						if (blob) return rangeResponse(blob, start, end, length);
					}
					if (image.sharedSources?.length) {
						if (!donors || Date.now() - refreshed > 10_000) {
							donors = donorInventory(image.sharedSources, storage);
							refreshed = Date.now();
						}
						const length = partLength(image, i);
						const refs = borrowedRanges(image.sharedSources, i, length, await donors);
						const blob = await readBorrowedRange(storage, refs, start, end + 1);
						if (blob) return rangeResponse(blob, start, end, length);
					}
				}
				const locks = globalThis.navigator?.locks;
				if (!res && storage && locks) {
					// Promote a boot read ahead of the sequential saver. Only fetch
					// the entire part while this version is already being downloaded.
					if (valid &&
						(await locks.query()).held?.some(lock => lock.name === cacheName + "/filling")) {
						res = await fillPart(image, i, storage, transport, { signal: init?.signal });
					}
				}
				if (res) {
					const blob = await res.blob();
					if (start <= end && end < blob.size) return rangeResponse(blob.slice(start, end + 1), start, end, blob.size);
				}
			} catch { /* Storage is best effort. */ }
		}
		return transport(input, init);
	};
}
