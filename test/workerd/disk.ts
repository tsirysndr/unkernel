// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { SparseBase } from "../../js/core/block.ts";
import { openSqliteDisk } from "../../js/workerd/disk.ts";

export class Sandbox {
	constructor(ctx) {
		const base = new SparseBase(8192, new Map([[0, new Uint8Array(4096).fill(17)]]));
		base.identity = "test-template-v1";
		this.disk = openSqliteDisk(ctx.storage, base);
	}

	async fetch(request) {
		const disk = await this.disk;
		if (request.method === "DELETE") await disk.reset();
		if (request.method === "PUT") {
			await disk.write(4094, [new Uint8Array([1, 2, 3, 4])]);
			await disk.flush();
		}
		const result = new Uint8Array(6);
		await disk.read(4093, [result]);
		return Response.json([...result]);
	}
}

export default {
	fetch(request, env) {
		const name = new URL(request.url).pathname;
		return env.DISKS.get(env.DISKS.idFromName(name)).fetch(request);
	},
};
