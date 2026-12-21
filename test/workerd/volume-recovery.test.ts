// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { test, expect } from "bun:test";
import { Database } from "bun:sqlite";
import { mkdtemp, open, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { connect } from "node:net";
import { once } from "node:events";
import { randomBytes } from "node:crypto";
import { volumeManager } from "../../native/examples/workerd/runtime/volumes.js";

test("a crashed attachment stays fenced across a manager restart", async () => {
	const directory = await mkdtemp(join(tmpdir(),"uk-volume-"));
	const provider = resolve("target/release/unkernel-remote-disk");
	const id = () => randomBytes(32).toString("hex");
	const body = {owner:id(),disk:id(),instance:id(),name:"recovery",gib:1};
	const manager = volumeManager(directory, provider);
	try {
		expect((await manager("create",body)).status).toBe(204);
		expect((await manager("attach",body)).status).toBe(204);
		const {uri,token} = await (await manager("open",body)).json();
		const port = Number(new URL(uri).port);
		const unauthorized = connect(port,"127.0.0.1");
		unauthorized.end("0".repeat(64));
		await once(unauthorized,"close");
		const socket = connect(port,"127.0.0.1");
		socket.write(Buffer.concat([Buffer.from(token+"UKDISK01"),Buffer.from([1])]));
		const [hello] = await once(socket,"data");
		expect(hello[8]).toBe(0);
		const competing = Bun.spawn([provider,join(directory,body.disk+".raw"),"--listen","127.0.0.1:0","--write"],{stderr:"ignore"});
		expect(await competing.exited).not.toBe(0);
		socket.destroy();
		await once(socket,"close");
		const recovered = volumeManager(directory,provider);
		expect((await (await recovered("list",body)).json())[0].state).toBe("recovery required");
		for (const op of ["open","detach","retire","delete"]) expect((await recovered(op,body)).status).toBe(409);
	} finally { await rm(directory,{recursive:true}); }
});

test("upgrading a single-slot database preserves assignments and outstanding writer leases", async () => {
	const directory = await mkdtemp(join(tmpdir(),"uk-volume-migrate-"));
	const id = () => randomBytes(32).toString("hex");
	const owner = id(), instance = id(), first = id(), second = id();
	try {
		const legacy = new Database(join(directory,"volumes.sqlite"));
		legacy.exec("CREATE TABLE volumes(id TEXT PRIMARY KEY, owner TEXT NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL, instance TEXT UNIQUE, lease TEXT)");
		const insert = legacy.query("INSERT INTO volumes VALUES(?,?,?,1073741824,?,?)");
		insert.run(first,owner,"data",instance,id());
		insert.run(second,owner,"data",null,null);
		legacy.close();
		const manager = volumeManager(directory,"unused");
		expect((await manager("open",{instance,disk:first})).status).toBe(409);
		expect((await manager("attach",{owner,instance,disk:second})).status).toBe(204);
		expect(await (await manager("assignments",{instance})).json()).toEqual([
			{disk:first,node:""},{disk:second,node:""}
		]);
		expect((await manager("retire",{instance})).status).toBe(409);
		expect((await manager("detach",{owner,instance,disk:second})).status).toBe(204);
		expect((await manager("detach",{owner,instance,disk:first})).status).toBe(409);
	} finally { await rm(directory,{recursive:true}); }
});

test.each(["ufs","zfs"])("%s volume creation is idempotent and retains mount identity across a manager restart", async (filesystem) => {
	const dir = await mkdtemp(join(tmpdir(),"uk-volume-format-"));
	const id = () => randomBytes(32).toString("hex");
	const body = {owner:id(), disk:id(), instance:id(), name:"data", gib:1, filesystem};
	try {
		const manage = volumeManager(dir,"unused");
		expect((await manage("create",body)).status).toBe(422);
		expect((await manage("create-formatted",body)).status).toBe(204);
		const image = Bun.file(join(dir,body.disk+".raw"));
		const marker = `UNKERNEL-EMPTY-V1 ${filesystem} ${body.disk}`;
		expect(await image.slice(0,marker.length).text()).toBe(marker);
		const fd = await open(join(dir,body.disk+".raw"), "r+");
		try { await fd.write("proof",0,"utf8"); } finally { await fd.close(); }
		expect((await manage("create-formatted",body)).status).toBe(204);
		expect(await image.slice(0,5).text()).toBe("proof");
		expect((await manage("create-formatted",{...body,filesystem:"btrfs"})).status).toBe(409);
		expect((await manage("attach",body)).status).toBe(204);
		const reopened = volumeManager(dir,"unused");
		expect(await (await reopened("assignments",{instance:body.instance})).json()).toEqual([
			{node:"",disk:body.disk,filesystem}
		]);
		const stranger = await (await reopened("list",{owner:id(),include_formats:true})).json();
		expect(stranger.disks).toEqual([]);
	} finally { await rm(dir,{recursive:true}); }
});

test("a blank marker beside existing data cannot authorize formatting", async () => {
	const dir = await mkdtemp(join(tmpdir(),"uk-marker-"));
	const id = () => randomBytes(32).toString("hex");
	const body = {disk:id(), owner:id(), instance:id(), filesystem:"ffs", name:"existing", gib:1};
	try {
		const manage = volumeManager(dir,"unused");
		expect((await manage("create-formatted",body)).status).toBe(204);
		expect((await manage("attach",body)).status).toBe(204);
		const file = await open(join(dir,body.disk+".raw"),"r+");
		try { await file.write("existing content",65536); } finally { await file.close(); }
		expect((await manage("open",body)).status).toBe(409);
		const [disk] = await (await manage("list",{owner:body.owner})).json();
		expect(disk.state).toBe("attached");
		expect(await Bun.file(join(dir,body.disk+".raw")).slice(65536,65552).text()).toBe("existing content");
	} finally { await rm(dir,{recursive:true}); }
});
