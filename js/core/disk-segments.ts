// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Translate logical disk reads to immutable 16 MiB CDN objects.
export const DISK_SEGMENT_BYTES = 16 * 1024 * 1024;

export function segmentedDiskFetch(url: string, size: number, request: typeof fetch = fetch): typeof fetch {
	if (!Number.isSafeInteger(size) || size <= 0) throw new Error("Invalid segmented disk size");
	return async (input, init) => {
		const headers = new Headers(init?.headers);
		const requested = headers.get("range");
		const range = /^bytes=(\d+)-(\d+)$/.exec(requested ?? "");
		if (String(input) !== url || (requested !== null && !range)) throw new Error("Expected a disk range request");
		const start = range ? Number(range[1]) : 0;
		const last = range ? Math.min(Number(range[2]), size - 1) : size - 1;
		if (!Number.isSafeInteger(start) || !Number.isSafeInteger(last) || start > last) throw new Error("Invalid disk range");
		let pos = start;
		const stream = new ReadableStream<Uint8Array>({
			async pull(controller) {
				const index = Math.floor(pos / DISK_SEGMENT_BYTES), base = index * DISK_SEGMENT_BYTES;
				const partSize = Math.min(DISK_SEGMENT_BYTES, size - base);
				const from = pos - base, to = Math.min(last - base, partSize - 1);
				headers.set("range", `bytes=${from}-${to}`);
				const part = await request(`${url}.parts/${index}.bin`, { ...init, headers });
				const whole = part.status === 200;
				const expected = whole ? partSize : to - from + 1;
				if (Number(part.headers.get("content-length")) !== expected ||
					!whole && (part.status !== 206 || part.headers.get("content-range") !== `bytes ${from}-${to}/${partSize}`)) {
					void part.body?.cancel().catch(() => {});
					throw new Error(`Invalid response to disk segment ${index}, bytes ${from}-${to}: HTTP ${part.status}`);
				}
				const bytes = new Uint8Array(await part.arrayBuffer());
				if (bytes.length !== expected) throw new Error(`Incomplete disk segment ${index}`);
				controller.enqueue(whole ? bytes.subarray(from, to + 1) : bytes);
				pos += to - from + 1;
				if (pos > last) controller.close();
			},
		});
		return new Response(stream, { status: range ? 206 : 200, headers: {
			...(range ? { "content-range": `bytes ${start}-${last}/${size}` } : {}),
			"content-length": String(last - start + 1),
			"cache-control": "public, immutable", etag: `"segments-${url.substring(url.lastIndexOf("/") + 1)}"`,
		} });
	};
}
