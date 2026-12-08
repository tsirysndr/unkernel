// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { encodeSnapshot, decodeSnapshot } from "../core/snapshot.ts";

const chunkBytes = 512 * 1024;

async function copyDisk(storage, send, signal, fresh = false) {
	const meta = storage.sql.exec("SELECT * FROM disk_meta").one();
	if (fresh) { meta.uid = crypto.randomUUID(); meta.gen = 0; }
	await send("meta", JSON.stringify(meta));
	let last = -1;
	for (;;) {
		signal?.throwIfAborted();
		const rows = storage.sql.exec("SELECT block,data FROM disk_blocks WHERE block>? ORDER BY block LIMIT 128", last).toArray();
		if (!rows.length) break;
		const batch = new Uint8Array(rows.length * 4100);
		const indices = new DataView(batch.buffer);
		for (const [i, row] of rows.entries()) {
			indices.setUint32(i * 4100, row.block);
			batch.set(new Uint8Array(row.data), i * 4100 + 4);
			last = row.block;
		}
		await send("blocks", batch);
	}
}

export async function copyStoppedDisk(storage, child, spec) {
	await copyDisk(storage, async (path, body) => {
		const reply = await child.fetch("http://child/import/" + path, { method: "PUT", body });
		if (!reply.ok) throw new Error("checkpoint disk write failed");
	}, undefined, true);
	const reply = await child.fetch("http://child/inherit", { method: "POST", body: JSON.stringify(spec) });
	if (!reply.ok) throw new Error("checkpoint configuration failed");
}

export async function forkSandbox(kernel, storage, child) {
	async function send(path, body) {
		const reply = await child.fetch("http://child/import/" + path, { method: "PUT", body });
		if (!reply.ok) throw new Error("child checkpoint write failed");
	}
	await kernel.snapshot({ hold: () => "continue", commitTimeoutMs: 120000, async commit(snapshot, signal) {
		await copyDisk(storage, send, signal);
		const bytes = encodeSnapshot(snapshot);
		for (let i = 0; i < bytes.length; i += chunkBytes) {
			signal.throwIfAborted();
			await send("ram/" + i, bytes.subarray(i, i + chunkBytes));
		}
	} });
}

export async function importCheckpoint(storage, path, request) {
	const sql = storage.sql;
	if (path === "/import/meta") {
		const m = await request.json();
		sql.exec("CREATE TABLE disk_meta (id INTEGER PRIMARY KEY, base TEXT, bytes INTEGER, uid TEXT, gen INTEGER)");
		sql.exec("INSERT INTO disk_meta VALUES(1,?,?,?,?)", m.base, m.bytes, m.uid, m.gen);
		sql.exec("CREATE TABLE disk_blocks (block INTEGER PRIMARY KEY, data BLOB NOT NULL)");
	} else {
		const data = await request.arrayBuffer();
		if (path === "/import/blocks") {
			const view = new DataView(data);
			storage.transactionSync(() => {
				for (let i = 0; i < data.byteLength; i += 4100)
					sql.exec("INSERT INTO disk_blocks VALUES(?,?)", view.getUint32(i), data.slice(i + 4, i + 4100));
			});
		} else {
			sql.exec("CREATE TABLE IF NOT EXISTS checkpoint (offset INTEGER PRIMARY KEY, data BLOB NOT NULL)");
			sql.exec("INSERT INTO checkpoint VALUES(?,?)", Number(path.split("/").pop()), data);
		}
	}
	return new Response(null, { status: 204 });
}

export function readCheckpoint(sql) {
	if (!sql.exec("SELECT name FROM sqlite_master WHERE name='checkpoint'").toArray().length) return;
	const bytes = new Uint8Array(sql.exec("SELECT SUM(length(data)) AS size FROM checkpoint").one().size);
	for (const row of sql.exec("SELECT * FROM checkpoint ORDER BY offset"))
		bytes.set(new Uint8Array(row.data), row.offset);
	return decodeSnapshot(bytes);
}
