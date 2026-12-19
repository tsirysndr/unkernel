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
		const res=await source("peer",{...JSON.parse(init.body),stream:undefined,...body});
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

test("local and remote disks keep independent leases and attachment order", async () => {
	const dir = mkdtempSync(join(tmpdir(),"ukdisk-multi-"));
	const id = () => randomBytes(32).toString("hex");
	const owner = id(), instance = id();
	const target = volumeManager(join(dir,"target"),resolve("target/release/unkernel-remote-disk"));
	const source = volumeManager(join(dir,"source"),resolve("target/release/unkernel-remote-disk"));
	const local = {owner,instance,disk:id()}, remote = {owner,instance,disk:id()};
	const original = globalThis.fetch;
	globalThis.fetch = async (_,init) => {
		const res = await source("peer",{...JSON.parse(init.body),stream:undefined,...remote});
		return res.status === 204 ? Response.json(null) : res;
	};
	try {
		for (const [manager,body] of [[target,local],[source,remote]] as const)
			expect((await manager("create",{...body,name:"data",gib:1})).status).toBe(204);
		expect((await target("attach",local)).status).toBe(204);
		expect((await target("attach",{...remote,remote:{node:"source",url:"https://gateway.test",token:id()}})).status).toBe(204);
		const assignments = await (await target("assignments",{instance})).json();
		expect(assignments).toEqual([{disk:local.disk,node:""},{disk:remote.disk,node:"source"}]);
		expect((await target("open",{instance})).status).toBe(409);
		const clients = [];
		for (const assignment of assignments) {
			const {uri,token} = await (await target("open",{instance,...assignment})).json();
			const client = await connectVolume(uri,token);
			const bytes = randomBytes(512);
			await client.request("write",0,512,bytes);
			clients.push({client,token,bytes});
		}
		for (const {client,token,bytes} of clients) {
			expect(await client.request("read",0,512)).toBe(bytes.toString("base64"));
			await client.request("flush",0,0);
			client.close();
			expect((await target("release",{instance,token})).status).toBe(204);
		}
		expect((await target("detach",local)).status).toBe(204);
		expect(await (await target("assignments",{instance})).json()).toEqual([assignments[1]]);
	} finally {globalThis.fetch=original;rmSync(dir,{recursive:true,force:true});}
});

test("control negotiation carries across leases and never replays a rejected mutation", async () => {
	const {peerCall} = await import("../../native/examples/workerd/runtime/volume-peer.js");
	const remote = {url:"https://negotiation.test/v1/workspaces/volume-access",token:randomBytes(32).toString("hex")};
	const formats: string[] = [];
	const original = globalThis.fetch;
	globalThis.fetch = async (_, init) => {
		formats.push(init.headers["Content-Type"]);
		if (formats.length === 1) return new Response(new Uint8Array(), {headers:{"Content-Type":"application/protobuf"}});
		if (formats.length === 2) return new Response(null, {status:415});
		return Response.json(null);
	};
	try {
		await peerCall(remote,{op:"attach"});
		await expect(peerCall({...remote},{op:"detach"})).rejects.toThrow();
		expect(formats).toEqual(["application/json","application/protobuf"]);
		await peerCall({...remote},{op:"attach"});
		expect(formats.at(-1)).toBe("application/json");
	} finally {globalThis.fetch=original;}
});
