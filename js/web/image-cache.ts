// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { DISK_SEGMENT_BYTES as PART } from "../core/disk-segments.ts";

export interface CacheImage { url: string; size: number }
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

async function inventory(image: CacheImage, store: CacheStorage) {
	const name = imageCacheName(image);
	const saved = new Set((await store.has(name) ? await (await store.open(name)).keys() : []).map(r => r.url));
	const missing: number[] = [];
	let bytes = 0;
	for (let i = 0; i < Math.ceil(image.size / PART); i++) {
		if (saved.has(partUrl(image, i))) bytes += partLength(image, i);
		else missing.push(i);
	}
	return { bytes, missing };
}
export async function cachedImageBytes(image: CacheImage, store = caches) {
	return (await inventory(image, store)).bytes;
}

// Both the foreground disk reader and the background saver can request a part.
// Recheck storage inside its lock so the winner publishes before waiters read it.
async function fillPart(image: CacheImage, i: number, store: CacheStorage, transport: typeof fetch, init: RequestInit) {
	const name = imageCacheName(image), url = partUrl(image, i), length = partLength(image, i);
	const fill = async () => {
		const existing = await store.match(url, { cacheName: name });
		if (existing) return existing;
		const cache = await store.open(name);
		const res = await transport(url, { ...init, credentials: "omit", cache: "default" });
		if (res.status !== 200 || Number(res.headers.get("content-length")) !== length) {
			await res.body?.cancel();
			throw new Error("Incomplete CDN response for disk part " + (i + 1));
		}
		const blob = await res.blob();
		if (blob.size !== length) throw new Error("Incomplete disk part " + (i + 1));
		init.signal?.throwIfAborted();
		const saved = new Response(blob, { headers: { "content-length": String(length) } });
		await cache.put(url, saved.clone());
		return saved;
	};
	const locks = globalThis.navigator?.locks;
	return locks ? locks.request(name + "/" + i, { signal: init.signal ?? undefined }, fill) : fill();
}
/** Caller serializes writes and removal across tabs with a per-image Web Lock. */
export async function saveImage(image: CacheImage, signal: AbortSignal, progress: (n: number) => void, store = caches, transport = fetch, priority: "background" | "normal" = "normal") {
	let { bytes, missing } = await inventory(image, store);
	progress(bytes);
	if (!missing.length) return;
	const stop = new AbortController();
	const cancel = AbortSignal.any([signal, stop.signal]);
	let next = 0;
	async function download() {
		while (next < missing.length) {
			cancel.throwIfAborted();
			const i = missing[next++]!, length = partLength(image, i);
			await fillPart(image, i, store, transport, { signal: cancel, priority: priority === "background" ? "low" : "auto" });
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

/** Reuse a saved part for any range. An evicted or unreadable part falls back to the CDN. */
export function savedPartFetch(image: CacheImage, transport: typeof fetch, store?: CacheStorage): typeof fetch {
	let cacheName: string;
	try { cacheName = imageCacheName(image); } catch { return transport; }
	return async (input, init) => {
		const url = String(input);
		const range = /^bytes=(\d+)-(\d+)$/.exec(new Headers(init?.headers).get("range") ?? "");
		if (range && url.startsWith(image.url + ".parts/") && init?.cache !== "reload" && init?.cache !== "no-store") {
			try {
				const storage = store ?? globalThis.caches;
				let res = await storage?.match(url, { cacheName });
				const locks = globalThis.navigator?.locks;
				if (!res && storage && locks) {
					// Promote a boot read ahead of the sequential saver. Only fetch
					// the entire part while this version is already being downloaded.
					const i = Number(url.slice(image.url.length + ".parts/".length, -4));
					if (Number.isSafeInteger(i) && i >= 0 && i * PART < image.size && partUrl(image, i) === url &&
						(await locks.query()).held?.some(lock => lock.name === cacheName + "/filling")) {
						res = await fillPart(image, i, storage, transport, { signal: init?.signal });
					}
				}
				if (res) {
					const blob = await res.blob(), start = Number(range[1]), end = Number(range[2]);
					if (start <= end && end < blob.size) return new Response(blob.slice(start, end + 1), {
						status: 206, headers: { "content-length": String(end - start + 1), "content-range": `bytes ${start}-${end}/${blob.size}` },
					});
				}
			} catch { /* Storage is best effort. */ }
		}
		return transport(input, init);
	};
}
