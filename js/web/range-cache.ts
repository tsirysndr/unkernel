// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { SharedDiskSource } from "./shared-parts.ts";
import { savedPartFetch } from "./image-cache.ts";
import { segmentedDiskFetch } from "../core/disk-segments.ts";
// Read-only ranges of published disk images. These entries never hold a
// guest's writes. Fixed slots bound disk use even when tabs write concurrently.
const CACHE = "unkernel-public-disk-ranges-v1";
const SLOTS = 128;
const MAX_BYTES = 4 * 1024 * 1024;
const IMMUTABLE_DISK = /\/distros\/[a-z0-9-]+-[a-f0-9]{16}\.(?:erofs|img|ext4)$/;
const REQUEST_RANGE = /^bytes=(\d+)-(\d+)$/;
const CONTENT_RANGE = /^bytes (\d+)-(\d+)\/(\d+)$/i;
const LABEL = "x-unkernel-disk-range";

/** The slot and full key are separate: a collision replaces an entry but cannot return another disk's bytes. */
function slotFor(identity: string): string {
	let hash = 2166136261;
	for (let i = 0; i < identity.length; i++) hash = Math.imul(hash ^ identity.charCodeAt(i), 16777619);
	return `https://unkernel-cache.invalid/disk-range/${(hash >>> 0) % SLOTS}`;
}

/** CacheStorage rejects status 206. Store the bytes as 200 and restore the range response on read. */
export function persistentRangeFetch(url: string, transport: typeof fetch = fetch, storage?: Pick<CacheStorage, "open">, segmentedSize?: number, sharedSources?: SharedDiskSource[]): typeof fetch {
	if (segmentedSize !== undefined) transport = segmentedDiskFetch(url, segmentedSize, savedPartFetch({ url, size: segmentedSize, sharedSources }, transport));
	const disk = new URL(url);
	if (disk.protocol !== "https:" || disk.username || disk.password || disk.search || disk.hash || !IMMUTABLE_DISK.test(disk.pathname))
		return transport;
	const cache = (async () => {
		try { return await (storage ?? globalThis.caches)?.open(CACHE); }
		catch { return undefined; }
	})();
	return async (input, init) => {
		const req = new Headers(init?.headers);
		const requested = REQUEST_RANGE.exec(req.get("range") ?? "");
		if (String(input) !== url || !requested || req.has("authorization") || init?.cache === "no-store")
			return transport(input, init);
		const start = Number(requested[1]), end = Number(requested[2]);
		if (!Number.isSafeInteger(start) || !Number.isSafeInteger(end) || end < start || end - start >= MAX_BYTES)
			return transport(input, init);
		const store = await cache;
		if (!store) return transport(input, init);
		const identity = `${disk.href} ${segmentedSize ? "segments " : ""}${requested[0]}`;
		const slot = slotFor(identity);
		try {
			if (init?.cache !== "reload") {
				const saved = await store.match(slot);
				if (saved?.headers.get(LABEL) === identity)
					return new Response(saved.body, { status: 206, headers: saved.headers });
			}
		} catch { /* Browser storage may be unavailable or evicted. */ }

		const response = await transport(input, init);
		const range = CONTENT_RANGE.exec(response.headers.get("content-range") ?? "");
		const total = Number(range?.[3]);
		const last = Math.min(total - 1, end);
		const length = last - start + 1;
		const policy = response.headers.get("cache-control") ?? "";
		if (response.status === 206 && range && Number.isSafeInteger(total) && total > start &&
			Number(range[1]) === start && Number(range[2]) === last &&
			Number(response.headers.get("content-length")) === length && !/\b(?:private|no-store)\b/i.test(policy)) {
			const headers = new Headers({ [LABEL]: identity });
			for (const name of ["content-range", "content-length", "content-type", "etag", "last-modified"]) {
				const value = response.headers.get(name);
				if (value) headers.set(name, value);
			}
			void response.clone().arrayBuffer().then(async (data) => {
				if (data.byteLength === length) await store.put(slot, new Response(data, { headers }));
			}).catch(() => {});
		}
		return response;
	};
}


/** Compose the published layout with optional persistent caching of logical ranges. */
export function browserDiskFetch(url: string, cacheRanges?: boolean, segmentedSize?: number, sharedSources?: SharedDiskSource[]): typeof fetch | undefined {
	if (cacheRanges) return persistentRangeFetch(url, fetch, undefined, segmentedSize, sharedSources);
	if (segmentedSize !== undefined) return segmentedDiskFetch(url, segmentedSize);
}
