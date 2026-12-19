// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Run with Bun and a release build of unkernel-remote-disk.
import { test, expect } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { randomBytes } from "node:crypto";
import { volumeManager } from "../../native/examples/workerd/runtime/volumes.js";
import { connectVolume } from "../../native/examples/workerd/runtime/volume-peer.js";

test("a second worker writes and releases an owner-scoped remote volume", async () => {
	const dir=mkdtempSync(join(tmpdir(),"ukdisk-peer-test-"));
	const id=()=>randomBytes(32).toString("hex");
	const body={owner:id(),instance:id(),disk:id()};
	const provider=resolve(process.env.UKDISK_TEST_PROVIDER || "target/release/unkernel-remote-disk");
	const source=volumeManager(join(dir,"source"),provider);
	const target=volumeManager(join(dir,"target"),provider);
	const remote={url:"https://gateway.test/v1/volume-access",token:id(),node:"source"};
	const original=globalThis.fetch;
	// Substitute only the HTTPS gateway hop; use real loopback providers on both ends.
	globalThis.fetch=async (url,init)=>{
		expect(url).toBe(remote.url);
		expect(init.headers.Authorization).toBe("Bearer "+remote.token);
		const res=await source("peer",{...JSON.parse(init.body),...body});
		return res.status===204?Response.json(null):res;
	};
	try {
		expect((await source("create",{...body,name:"scratch",gib:1})).status).toBe(204);
		expect((await source("peer",{...body,owner:id(),op:"attach"})).status).toBe(404);
		expect((await target("attach",{...body,remote})).status).toBe(204);
		const {uri,token}=await (await target("open",{instance:body.instance})).json();
		const client=await connectVolume(uri,token);
		const data=randomBytes(600000);
		await client.request("write",128,data.length,data);
		await client.request("flush",0,0);
		expect(await client.request("read",128,data.length)).toBe(data.toString("base64"));
		expect((await source("delete",body)).status).toBe(409);
		client.close();
		expect((await target("release",{instance:body.instance,token})).status).toBe(204);
		expect((await target("retire",{instance:body.instance})).status).toBe(204);
		expect((await source("delete",body)).status).toBe(204);
	} finally {globalThis.fetch=original;rmSync(dir,{recursive:true,force:true});}
},20000);
