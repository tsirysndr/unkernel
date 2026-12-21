// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import { Database } from "bun:sqlite";
import { randomBytes, timingSafeEqual } from "node:crypto";
import { mkdirSync, statfsSync } from "node:fs";
import { join } from "node:path";
import { providerControl } from "../workerd/runtime/provider-control.js";
import { volumeManager } from "../workerd/runtime/volumes.js";

const [directory, flag, bind] = process.argv.slice(2);
const match = /^127\.0\.0\.1:(\d+)$/.exec(bind ?? "");
if (!match || flag !== "--listen" || !process.env.UNKERNEL_API_TOKEN || !process.env.UNKERNEL_WORKERD_VOLUME_PROVIDER)
	throw Error("Storage requires a private loopback listener, API token and volume provider");
mkdirSync(directory,{recursive:true,mode:0o700});
const db = new Database(join(directory,"identity.sqlite"));
db.exec("CREATE TABLE IF NOT EXISTS identity (slot INTEGER PRIMARY KEY,id TEXT NOT NULL)");
db.query("INSERT OR IGNORE INTO identity VALUES(1,?)").run(randomBytes(16).toString("hex"));
const {id} = db.query("SELECT id FROM identity WHERE slot=1").get();
const volumes = volumeManager(join(directory,"volumes"),process.env.UNKERNEL_WORKERD_VOLUME_PROVIDER);
const auth = Buffer.from("Bearer "+process.env.UNKERNEL_API_TOKEN);
Bun.serve({hostname:"127.0.0.1",port:Number(match[1]),maxRequestBodySize:524288,async fetch(req){
	const actual=Buffer.from(req.headers.get("Authorization") ?? "");
	if (actual.length!==auth.length || !timingSafeEqual(actual,auth)) return new Response(null,{status:401});
	const expected=req.headers.get("X-Unkernel-Node");
	if (expected && expected!==id) return new Response(null,{status:409});
	const path=new URL(req.url).pathname;
	if (path==="/v1/ssh-node" && req.method==="GET") return Response.json({id,keys:[],storage_only:true});
	if(path==="/v1/ssh-node/resources" && req.method==="GET"){
		const fs=statfsSync(directory);
		return Response.json({cpus:0,memory_bytes:0,disk_bytes:fs.bavail*fs.bsize});
	}
	if (path==="/v1/workspace-disks/control" && req.method==="POST") return providerControl(req,volumes);
	if (path==="/v1/workspace-disks" && req.method==="POST"){
		const body=await req.json();
		if (["list","create","create-formatted","delete","peer"].includes(body.action)) {
			const response = await volumes(body.action,body);
			response.headers.set("x-unkernel-disk-control","protobuf-v1");
			return response;
		}
	}
	return new Response(null,{status:404});
}});
