// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import test from "node:test";
import { DISK_SEGMENT_BYTES as PART, segmentedDiskFetch } from "../js/core/disk-segments.ts";
import { cachedImageBytes, compactImage, imageDownloadBytes, imageCacheName, olderImageCaches, savedPartFetch, saveImage } from "../js/web/image-cache.ts";

import { DELTA, removeImageCache } from "../js/web/shared-parts.ts";

function memoryStore() {
	const names = new Map<string, Map<string, Response>>();
	return {
		keys: async () => [...names.keys()],
		has: async (name: string) => names.has(name),
		delete: async (name: string) => names.delete(name),
		match: async (url: string, { cacheName }: { cacheName: string }) => names.get(cacheName)?.get(url)?.clone(),
		open: async (name: string) => {
			const parts = names.get(name) ?? new Map<string, Response>();
			names.set(name, parts);
			return {
				keys: async () => [...parts.keys()].map(url => new Request(url)),
				match: async (key: Request | string) => parts.get(typeof key === "string" ? key : key.url)?.clone(),
				delete: async (key: Request | string) => parts.delete(typeof key === "string" ? key : key.url),
				put: async (key: Request | string, res: Response) => { parts.set(typeof key === "string" ? key : key.url, res); },
			};
		},
	} as unknown as CacheStorage;
}

test("resume missing immutable parts and read across their boundary offline from a fresh disk", async () => {
	const image = { url: "https://cdn.example/distros/test-0123456789abcdef.img", size: PART + 3 };
	const store = memoryStore(), signal = new AbortController().signal;
	const name = imageCacheName(image);
	const first = new Uint8Array(PART);
	first[PART - 1] = 42;
	await (await store.open(name)).put(image.url + ".parts/0.bin", new Response(first));
	const other = await store.open("writable-test-sentinel");
	await other.put("https://example.org/user-file", new Response("user data"));
	let requests = 0;
	assert.equal(await cachedImageBytes(image, store), PART);
	await assert.rejects(saveImage(image, signal, () => {}, store, async () => new Response("x", { headers: { "content-length": "3" } })), /Incomplete disk part/);
	assert.equal(await cachedImageBytes(image, store), PART);
	await saveImage(image, signal, () => {}, store, async (url, init) => {
		assert.equal(init?.priority, "low");
		assert.equal(url, image.url + ".parts/1.bin");
		requests++;
		return new Response(Uint8Array.of(1, 2, 3), { headers: { "content-length": "3" } });
	}, "background");
	assert.equal(requests, 1);
	assert.equal(await cachedImageBytes(image, store), image.size);
	const offline = async () => { throw new Error("offline"); };
	await saveImage(image, signal, () => {}, store, offline);
	const disk = segmentedDiskFetch(image.url, image.size, savedPartFetch(image, offline, store));
	const read = () => disk(image.url, { headers: { range: `bytes=${PART - 1}-${PART + 1}` } });
	assert.deepEqual([...new Uint8Array(await (await read()).arrayBuffer())], [42, 1, 2]);
	const changed = { ...image, url: image.url.replace("0123456789abcdef", "fedcba9876543210") };
	assert.equal(await cachedImageBytes(changed, store), 0);
	assert.deepEqual(await olderImageCaches(changed, store), [name]);
	assert.deepEqual(await olderImageCaches(image, store), []);
	await store.delete(name);
	assert.equal(await cachedImageBytes(image, store), 0);
	await assert.rejects((await read()).arrayBuffer(), /offline/);
	assert.equal(await (await store.match("https://example.org/user-file", { cacheName: "writable-test-sentinel" }))?.text(), "user data");
});

test("two boot readers promote the same missing part and the background saver reuses it", async () => {
	const image = { url: "https://cdn.example/distros/debian-0123456789abcdef.erofs", size: PART + 3 };
	const store = memoryStore(), started = Promise.withResolvers<void>(), unblock = Promise.withResolvers<void>();
	const calls: string[] = [];
	const transport: typeof fetch = async (input, init) => {
		assert.equal(new Headers(init?.headers).has("range"), false);
		const url = String(input);
		calls.push(url);
		const length = url.endsWith("/0.bin") ? PART : 3;
		if (length === PART) { started.resolve(); await unblock.promise; }
		return new Response(new Uint8Array(length).fill(42), { headers: { "content-length": String(length) } });
	};
	const saving = saveImage(image, new AbortController().signal, () => {}, store, transport, "background");
	try {
		await started.promise;
		const requests = [0, 1].map(i => savedPartFetch(image, transport, store)(image.url + ".parts/1.bin", {
			headers: { range: `bytes=${i}-${i}` },
		}));
		for (const res of await Promise.all(requests)) {
			assert.equal(res.status, 206);
			assert.deepEqual(new Uint8Array(await res.arrayBuffer()), Uint8Array.of(42));
		}
	} finally { unblock.resolve(); await saving; }
	assert.deepEqual(calls, [image.url + ".parts/0.bin", image.url + ".parts/1.bin"]);
});

test("a Debian variant stores and downloads only literal bytes and survives removal of the donor", async () => {
	const store = memoryStore(), signal = new AbortController().signal;
	const base = { url: "https://cdn.example/distros/debian-0123456789abcdef.erofs", size: 8 };
	const child = { url: "https://cdn.example/distros/debian-dev-fedcba9876543210.erofs", size: 8,
		sharedSources: [{...base, runs: [[0, 1, 4], [6, 6, 2]]}] };
	const baseUrl = base.url + ".parts/0.bin", url = child.url + ".parts/0.bin";
	await (await store.open(imageCacheName(base))).put(baseUrl, new Response("abcdefgh"));
	assert.equal(await imageDownloadBytes(child, store), 2);
	const calls: string[] = [];
	await saveImage(child, signal, () => {}, store, async (request, init) => {
		assert.equal(String(request), url);
		calls.push(new Headers(init?.headers).get("range")!);
		return new Response("XY", {status: 206, headers: {"content-range": "bytes 4-5/8"}});
	});
	assert.deepEqual(calls, ["bytes=4-5"]);
	assert.equal(await cachedImageBytes(child, store), 8);
	assert.equal(await (await store.match(url + DELTA, {cacheName: imageCacheName(child)}))!.text(), "XY");
	assert.equal(await store.match(url, {cacheName: imageCacheName(child)}), undefined);
	const offline = async () => { throw Error("unexpected network request"); };
	const reader = savedPartFetch(child, offline, store);
	const read = async (range: string) => (await reader(url, {headers: {range}})).text();
	assert.equal(await read("bytes=0-7"), "bcdeXYgh");
	assert.equal(await read("bytes=2-6"), "deXYg");
	await removeImageCache(imageCacheName(base), store);
	assert.equal(await read("bytes=1-6"), "cdeXYg");
	await removeImageCache(imageCacheName(child), store);
	assert.deepEqual(await store.keys(), []);
});

test("older full copies compact in place and recover if an older tab evicts the donor", async () => {
	const store = memoryStore(), signal = new AbortController().signal;
	const base = { url: "https://cdn.example/distros/debian-0123456789abcdef.erofs", size: 6 };
	const child = { url: "https://cdn.example/distros/debian-services-fedcba9876543210.erofs", size: 4,
		sharedSources: [{...base, runs: [[0, 2, 4]]}] };
	const url = child.url + ".parts/0.bin";
	await (await store.open(imageCacheName(base))).put(base.url + ".parts/0.bin", new Response("abcdef"));
	const cache = await store.open(imageCacheName(child));
	await cache.put(url, new Response("cdef"));
	await compactImage(child, signal, store);
	assert.equal(await cache.match(url), undefined);
	assert.equal(await (await cache.match(url + DELTA))!.text(), "");
	const offline = async () => { throw Error("unexpected network"); };
	assert.equal(await (await savedPartFetch(child, offline, store)(url, { headers: {range: "bytes=0-3"} })).text(), "cdef");
	await store.delete(imageCacheName(base));
	assert.equal(await cachedImageBytes(child, store), 0);
	await saveImage(child, signal, () => {}, store, async () => new Response("cdef", {headers: {"content-length": "4"}}));
	assert.equal(await cachedImageBytes(child, store), 4);
	assert.equal(await cache.match(url + DELTA), undefined);
});

test("reopens a missing cache entry and retries with fresh bytes without downloading twice", async () => {
	const image = { url: "https://cdn.example/distros/cache-0123456789abcdef.img", size: 3 };
	const store = memoryStore(), open = store.open.bind(store);
	let writes = 0, downloads = 0;
	store.open = async name => {
		const cache = await open(name);
		const put = cache.put.bind(cache);
		cache.put = async (key, response) => {
			if (++writes === 1) {
				await response.arrayBuffer();
				await store.delete(name);
				throw new TypeError("Failed to execute 'put' on 'Cache': Entry was not found.");
			}
			return put(key, response);
		};
		return cache;
	};
	await saveImage(image, new AbortController().signal, () => {}, store, async () => {
		downloads++;
		return new Response("abc", {headers: {"content-length": "3"}});
	});
	assert.equal(writes, 2);
	assert.equal(downloads, 1);
	const hit = await store.match(image.url + ".parts/0.bin", {cacheName: imageCacheName(image)});
	assert.equal(await hit?.text(), "abc");
});

test("a disconnected part body retries the same range and an interrupted cache fill resumes", async () => {
	const image = { url: "https://cdn.example/distros/test-0123456789abcdef.img", size: 3 };
	const store = memoryStore();
	let reads = 0;
	const read = savedPartFetch(image, async (_url, init) => {
		assert.equal(new Headers(init?.headers).get("range"), "bytes=1-2");
		const body = ++reads === 1 ? new ReadableStream({ start(c) { c.error(new TypeError("connection lost")); } }) : "bc";
		return new Response(body, { status: 206, headers: { "content-range": "bytes 1-2/3", "content-length": "2" } });
	}, store);
	assert.equal(await (await read(image.url + ".parts/0.bin", { headers: { range: "bytes=1-2" } })).text(), "bc");
	assert.equal(reads, 2);
	let saves = 0;
	await saveImage(image, new AbortController().signal, () => {}, store, async () => {
		if (++saves === 1) return new Response(null, { status: 503 });
		return new Response("abc", { headers: { "content-length": "3" } });
	});
	assert.equal(await cachedImageBytes(image, store), 3);
	assert.equal(saves, 2);
});
