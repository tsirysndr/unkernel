// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { RemoteDisk } from "./remote-disk.js";
import { bsdBase } from "./bsd-base.js";
import kernelModule from "kernel.wasm";
import { readKwsparse } from "../core/kwsparse.ts";
import { bundledBoot } from "../core/kernel.ts";

export const sha256 = async bytes => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)), b => b.toString(16).padStart(2, "0")).join("");
const bad = message => new Response(message, { status: 409 });
const hashPattern = /^[a-f0-9]{64}$/;

// Only operator-staged files in the read-only import binding can create a machine.
export async function restoreMachine(registry, owner, instance) {
	const path = "http://imports/" + owner + "/" + instance + "/";
	const res = await registry.env.IMPORTS.fetch(path + "machine.json");
	if (!res.ok) return new Response("no staged machine", { status: 404 });
	const metadata = await res.arrayBuffer();
	const transfer = await sha256(metadata);
	const m = JSON.parse(new TextDecoder().decode(metadata));
	if (m.image && (typeof m.image !== "string" || !hashPattern.test(m.image))) return bad("invalid image digest");
	const current = Object.hasOwn(registry.env.CATALOG, m.guest) && registry.env.CATALOG[m.guest];
	const image = bsdBase(current, m.image);
	if (!image || m.owner !== owner || m.instance !== instance || m.cpus !== registry.cpus ||
		m.memory !== registry.memoryMiB || typeof m.name !== "string" || !m.name.length ||
		typeof m.network !== "boolean" || (m.network && registry.env.NETWORK !== "1") || !hashPattern.test(m.manifest) ||
		!Number.isInteger(m.seconds) || m.seconds < 1 || m.seconds > 86400 ||
		(m.image && m.image !== image.digest)) return bad("incompatible machine manifest");
	if (image !== current && !(await registry.env.IMAGES.fetch("http://images/" + image.path, { method: "HEAD" })).ok)
		return bad("required BSD base image unavailable");
	let [row] = registry.sql.exec("SELECT * FROM machines WHERE owner=? OR instance=?", owner, instance);
	if (!row) {
		if (registry.full()) return bad("worker capacity reached");
		const id = crypto.randomUUID().replaceAll("-", "");
		registry.sql.exec("INSERT INTO machines(owner,id,instance,guest,pending,import_hash,name) VALUES(?,?,?,?,1,?,?)",
			owner, id, instance, m.guest, transfer, m.name);
		[row] = registry.sql.exec("SELECT * FROM machines WHERE owner=?", owner);
	}
	if (row.owner !== owner || row.instance !== instance || row.guest !== m.guest) return bad("machine identity collision");
	if (row.import_hash !== transfer) {
		// A newly fenced source may have changed since a failed migration. Never mix its blocks with a previous import.
		if (!row.pending || row.parent || !hashPattern.test(m.replaces) || row.import_hash !== m.replaces)
			return bad("machine identity collision");
		const id = crypto.randomUUID().replaceAll("-", "");
		registry.sql.exec("UPDATE machines SET id=?,import_hash=?,name=? WHERE id=? AND pending=1 AND import_hash=?",
			id, transfer, m.name, row.id, m.replaces);
		[row] = registry.sql.exec("SELECT * FROM machines WHERE owner=?", owner);
		if (row.id !== id) return bad("staged import changed");
	}
	if (!row.pending) return Response.json({ ready: true });
	const reply = await registry.sandbox(row.id).fetch("http://sandbox/cold-import", { method: "POST", body: JSON.stringify(m) });
	if (!reply.ok) return reply;
	const progress = await reply.json();
	if (progress.ready && !registry.sql.exec("UPDATE machines SET pending=0 WHERE id=? AND import_hash=?", row.id, transfer).rowsWritten)
		return bad("staged import changed");
	return Response.json(progress);
}

export async function importDisk(box, machine) {
	const store = box.ctx.storage;
	const sql = store.sql;
	const path = "http://imports/" + machine.owner + "/" + machine.instance + "/";
	const response = await box.env.IMPORTS.fetch(path + "disk.json");
	if (!response.ok) return bad("missing disk manifest");
	const bytes = await response.arrayBuffer();
	if (await sha256(bytes) !== machine.manifest) return bad("disk manifest changed");
	const disk = JSON.parse(new TextDecoder().decode(bytes));
	const image = bsdBase(box.env.CATALOG[machine.guest], disk.base);
	if (machine.image && image.digest !== machine.image) return bad("disk base differs from machine manifest");
	if (!Number.isSafeInteger(disk.size) || disk.size < 1 || !Array.isArray(disk.chunks))
		return bad("invalid disk geometry");
	sql.exec("CREATE TABLE IF NOT EXISTS cold_progress (slot INTEGER PRIMARY KEY, cursor INTEGER NOT NULL)");
	sql.exec("INSERT OR IGNORE INTO cold_progress VALUES (1,0)");
	const idx = sql.exec("SELECT cursor FROM cold_progress").one().cursor;
	if (image.system === "zircon") {
		const chunkSize = 1024 * 1024;
		if (disk.format !== "zbi" || !hashPattern.test(disk.hash) ||
			disk.size > Number(box.env.MEMORY_MIB) * chunkSize || disk.chunks.length !== Math.ceil(disk.size / chunkSize))
			return bad("invalid Zircon boot image");
		sql.exec("CREATE TABLE IF NOT EXISTS cold_zbi (part INTEGER PRIMARY KEY, data BLOB NOT NULL)");
		if (idx < disk.chunks.length) {
			const r = await box.env.IMPORTS.fetch(path + idx);
			if (!r.ok) return bad("boot image chunk unavailable");
			const data = await r.arrayBuffer();
			if (data.byteLength !== Math.min(chunkSize, disk.size - idx * chunkSize) || await sha256(data) !== disk.chunks[idx])
				return bad("invalid boot image chunk");
			store.transactionSync(() => {
				if (sql.exec("SELECT cursor FROM cold_progress").one().cursor !== idx) return;
				sql.exec("INSERT INTO cold_zbi VALUES(?,?)", idx, data);
				sql.exec("UPDATE cold_progress SET cursor=?", idx + 1);
			});
			return Response.json({ cursor: idx + 1, total: disk.chunks.length });
		}
		await store.put("coldZbi", { bytes: disk.size, digest: disk.hash });
	} else {
		if (!box.coldBase) {
			if (image.system === "linux") {
				const data = bundledBoot(kernelModule).datadisk;
				box.coldBase = { digest: await sha256(data), size: (await readKwsparse(data)).size };
			} else if (image.uri) {
				const disk = await RemoteDisk.open(box.env.DISK_NET, image.uri);
				try { box.coldBase = { digest: image.digest, size: disk.size }; }
				finally { await disk.close(); }
			} else {
				const head = await box.env.IMAGES.fetch("http://images/" + image.path, { method: "HEAD" });
				if (!head.ok) return bad("base image unavailable");
				box.coldBase = { digest: image.digest, size: Number(head.headers.get("Content-Length")) };
			}
		}
		const { digest: base, size } = box.coldBase;
		if (disk.base !== base || disk.size !== size || disk.size % 4096)
			return bad("disk base or size mismatch");
		sql.exec("CREATE TABLE IF NOT EXISTS disk_meta (id INTEGER PRIMARY KEY, base TEXT NOT NULL, bytes INTEGER NOT NULL, uid TEXT NOT NULL, gen INTEGER NOT NULL)");
		sql.exec("INSERT OR IGNORE INTO disk_meta VALUES(1,?,?,?,0)", base, disk.size, crypto.randomUUID());
		sql.exec("CREATE TABLE IF NOT EXISTS disk_blocks (block INTEGER PRIMARY KEY, data BLOB NOT NULL)");
		if (idx < disk.chunks.length) {
			const r = await box.env.IMPORTS.fetch(path + idx);
			if (!r.ok) return bad("disk chunk unavailable");
			const buf = await r.arrayBuffer();
			if (!buf.byteLength || buf.byteLength % 4100 || buf.byteLength > 256 * 4100 || await sha256(buf) !== disk.chunks[idx])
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
	}
	await store.put("diskBytes", disk.size);
	await store.put("spec", {owner:machine.owner,instance:machine.instance,guest:machine.guest,seconds:machine.seconds,network:!!machine.network});
	if (Number.isInteger(machine.day) && machine.day === Math.floor(Date.now()/86400000) && Number.isInteger(machine.used))
		await store.put("lease", { day:machine.day, seconds:machine.seconds, deadline:Date.now()+1000*Math.max(0,machine.seconds-machine.used) });
	await store.sync();
	return Response.json({ ready:true });
}
