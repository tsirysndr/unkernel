// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import kernelModule from "kernel.wasm";
import { readKwsparse } from "../core/kwsparse.ts";
import { bundledBoot } from "../core/kernel.ts";

const hex = async bytes => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), b => b.toString(16).padStart(2, "0")).join("");
const bad = message => new Response(message, { status: 409 });
const hashPattern = /^[a-f0-9]{64}$/;

// Only operator-staged files in the read-only import binding can create a machine.
export async function restoreMachine(registry, owner, instance) {
	const path = "http://imports/" + owner + "/" + instance + "/";
	const res = await registry.env.IMPORTS.fetch(path + "machine.json");
	if (!res.ok) return new Response("no staged machine", { status: 404 });
	const metadata = await res.arrayBuffer();
	const transfer = await hex(metadata);
	const m = JSON.parse(new TextDecoder().decode(metadata));
	const image = Object.hasOwn(registry.env.CATALOG, m.guest) && registry.env.CATALOG[m.guest];
	if (!image || m.owner !== owner || m.instance !== instance || m.cpus !== registry.cpus ||
		m.memory !== registry.memoryMiB || typeof m.name !== "string" || !m.name.length ||
		typeof m.network !== "boolean" || (m.network && registry.env.NETWORK !== "1") || !hashPattern.test(m.manifest) ||
		!Number.isInteger(m.seconds) || m.seconds < 1 || m.seconds > 86400 ||
		(m.image && m.image !== image.digest)) return bad("incompatible machine manifest");
	let [row] = registry.sql.exec("SELECT * FROM machines WHERE owner=? OR instance=?", owner, instance);
	if (!row) {
		if (registry.full()) return bad("worker capacity reached");
		const id = crypto.randomUUID().replaceAll("-", "");
		registry.sql.exec("INSERT INTO machines(owner,id,instance,guest,pending,import_hash,name) VALUES(?,?,?,?,1,?,?)",
			owner, id, instance, m.guest, transfer, m.name);
		[row] = registry.sql.exec("SELECT * FROM machines WHERE owner=?", owner);
	}
	if (row.owner !== owner || row.instance !== instance || row.import_hash !== transfer || row.guest !== m.guest) return bad("machine identity collision");
	if (!row.pending) return Response.json({ ready: true });
	const reply = await registry.sandbox(row.id).fetch("http://sandbox/cold-import", { method: "POST", body: JSON.stringify(m) });
	if (!reply.ok) return reply;
	const progress = await reply.json();
	if (progress.ready) registry.sql.exec("UPDATE machines SET pending=0 WHERE id=?", row.id);
	return Response.json(progress);
}

export async function importDisk(box, machine) {
	const store = box.ctx.storage;
	const sql = store.sql;
	const path = "http://imports/" + machine.owner + "/" + machine.instance + "/";
	const response = await box.env.IMPORTS.fetch(path + "disk.json");
	if (!response.ok) return bad("missing disk manifest");
	const bytes = await response.arrayBuffer();
	if (await hex(bytes) !== machine.manifest) return bad("disk manifest changed");
	const disk = JSON.parse(new TextDecoder().decode(bytes));
	const image = box.env.CATALOG[machine.guest];
	if (!box.coldBase) {
		if (image.system === "linux") {
			const data = bundledBoot(kernelModule).datadisk;
			box.coldBase = { digest: await hex(data), size: (await readKwsparse(data)).size };
		} else {
			if (image.system === "zircon") return bad("Zircon uses an ephemeral root");
			const head = await box.env.IMAGES.fetch("http://images/" + image.path, { method: "HEAD" });
			if (!head.ok) return bad("base image unavailable");
			box.coldBase = { digest: image.digest, size: Number(head.headers.get("Content-Length")) };
		}
	}
	const { digest: base, size } = box.coldBase;
	if (disk.base !== base || disk.size !== size || !Number.isSafeInteger(disk.size) || disk.size <= 0 || disk.size % 4096 || !Array.isArray(disk.chunks))
		return bad("disk base or size mismatch");
	sql.exec("CREATE TABLE IF NOT EXISTS cold_progress (slot INTEGER PRIMARY KEY, cursor INTEGER NOT NULL)");
	sql.exec("INSERT OR IGNORE INTO cold_progress VALUES (1,0)");
	sql.exec("CREATE TABLE IF NOT EXISTS disk_meta (id INTEGER PRIMARY KEY, base TEXT NOT NULL, bytes INTEGER NOT NULL, uid TEXT NOT NULL, gen INTEGER NOT NULL)");
	sql.exec("INSERT OR IGNORE INTO disk_meta VALUES(1,?,?,?,0)", base, disk.size, crypto.randomUUID());
	sql.exec("CREATE TABLE IF NOT EXISTS disk_blocks (block INTEGER PRIMARY KEY, data BLOB NOT NULL)");
	const idx = sql.exec("SELECT cursor FROM cold_progress").one().cursor;
	if (idx < disk.chunks.length) {
		const r = await box.env.IMPORTS.fetch(path + idx);
		if (!r.ok) return bad("disk chunk unavailable");
		const buf = await r.arrayBuffer();
		if (!buf.byteLength || buf.byteLength % 4100 || buf.byteLength > 256 * 4100 || await hex(buf) !== disk.chunks[idx])
			return bad("invalid disk chunk");
		const view = new DataView(buf);
		store.transactionSync(() => {
			if (sql.exec("SELECT cursor FROM cold_progress").one().cursor !== idx) return;
			for (let off = 0; off < buf.byteLength; off += 4100) {
				const block = view.getUint32(off, true);
				if (block >= disk.size / 4096) throw Error("block exceeds disk size");
				sql.exec("INSERT INTO disk_blocks VALUES(?,?)", block, buf.slice(off+4, off+4100));
			}
			sql.exec("UPDATE cold_progress SET cursor=?", idx+1);
		});
		return Response.json({ cursor: idx+1, total: disk.chunks.length });
	}
	await store.put("diskBytes", disk.size);
	await store.put("spec", {owner:machine.owner,instance:machine.instance,guest:machine.guest,seconds:machine.seconds,network:!!machine.network});
	if (Number.isInteger(machine.day) && machine.day === Math.floor(Date.now()/86400000) && Number.isInteger(machine.used))
		await store.put("lease", { day:machine.day, seconds:machine.seconds, deadline:Date.now()+1000*Math.max(0,machine.seconds-machine.used) });
	await store.sync();
	return Response.json({ ready:true });
}
