// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import test from "node:test";
import { DISK_SEGMENT_BYTES as PART, segmentedDiskFetch } from "../js/core/disk-segments.ts";
import { cachedImageBytes, imageCacheName, olderImageCaches, savedPartFetch, saveImage } from "../js/web/image-cache.ts";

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
				put: async (url: string, res: Response) => { parts.set(url, res); },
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
