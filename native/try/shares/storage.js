// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Private transport from the gateway to its dedicated R2 bucket.
export default {
	async fetch(request, env) {
		const key = new URL(request.url).pathname.slice(1);
		if (
			!env.GATEWAY_SECRET ||
			request.headers.get("authorization") !== "Bearer " + env.GATEWAY_SECRET ||
			!/^[a-f0-9]{64}\/[0-9]{1,4}$/.test(key)
		)
			return new Response(null, { status: 404 });
		if (request.method === "PUT") {
			const size = Number(request.headers.get("content-length"));
			if (!(size > 0 && size <= 8 * 1024 * 1024)) return new Response(null, { status: 413 });
			await env.SNAPSHOTS.put(key, request.body);
			return new Response(null, { status: 201 });
		}
		if (request.method === "GET") {
			const object = await env.SNAPSHOTS.get(key);
			return object
				? new Response(object.body, { headers: { "cache-control": "no-store", "content-length": String(object.size) } })
				: new Response(null, { status: 404 });
		}
		return new Response(null, { status: 405 });
	},
};
