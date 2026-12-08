// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

export async function checkpoint(registry, request, id, op) {
	const { sql } = registry;
	const box = key => registry.sandbox(key);
	const reply = (status, error) => Response.json({ error }, { status });
	const created = () => new Response(null, { status: 201 });
	const current = sql.exec("SELECT * FROM checkpoints WHERE id=?", id).toArray()[0];
	if (op === "delete") {
		if (!current) return new Response(null, { status: 204 });
		if (!(await box(current.disk).fetch("http://disk/purge")).ok) return reply(503, "checkpoint cleanup failed");
		sql.exec("DELETE FROM checkpoints WHERE id=?", id);
		return new Response(null, { status: 204 });
	}
	const body = await request.json();
	if (op === "capture") {
		const source = sql.exec("SELECT id,guest FROM machines WHERE owner=? AND instance=? AND pending=0",
			body.owner, body.instance).toArray()[0];
		if (!source) return reply(404, "unknown source");
		if (current?.ready) return created();
		if (!current && registry.full()) return reply(429, "worker capacity reached");
		const disk = current?.disk ?? crypto.randomUUID().replaceAll("-", "");
		sql.exec("INSERT OR IGNORE INTO checkpoints VALUES(?,?,?,0)", id, disk, source.guest);
		await box(disk).fetch("http://disk/purge");
		const result = await box(source.id).fetch("http://source/capture-disk/" + disk, { method: "POST", body: "{}" });
		if (!result.ok) return result;
		sql.exec("UPDATE checkpoints SET ready=1 WHERE id=?", id);
		return created();
	}
	if (!current?.ready) return reply(404, "unknown checkpoint");
	const { owner, seconds, network } = body;
	if (!/^[a-f0-9]{64}$/.test(owner) || !Number.isInteger(seconds) || seconds < 1 || seconds > 86400 ||
		typeof network !== "boolean" || (network && registry.env.NETWORK !== "1"))
		return reply(422, "invalid fork settings");
	const existing = sql.exec("SELECT * FROM machines WHERE owner=?", owner).toArray()[0];
	if (existing && existing.parent !== id) return reply(409, "fork identity collision");
	if (existing && !existing.pending) return created();
	if (!existing && registry.full()) return reply(429, "worker capacity reached");
	const random = () => crypto.randomUUID().replaceAll("-", "");
	const disk = existing?.id ?? random(), instance = existing?.instance ?? random() + random();
	sql.exec("INSERT OR IGNORE INTO machines(owner,id,instance,parent,guest,pending) VALUES(?,?,?,?,?,1)",
		owner, disk, instance, id, current.guest);
	try {
		await box(disk).fetch("http://child/purge");
		const result = await box(current.disk).fetch("http://checkpoint/fork-disk/" + disk, {
			method: "POST", body: JSON.stringify({ owner, instance, seconds, network })
		});
		if (!result.ok) return result;
		sql.exec("UPDATE machines SET pending=0 WHERE owner=?", owner);
		return created();
	} finally {
		if (sql.exec("SELECT pending FROM machines WHERE owner=?", owner).one().pending) {
			await box(disk).fetch("http://child/purge");
			sql.exec("DELETE FROM machines WHERE owner=? AND pending=1", owner);
		}
	}
}
