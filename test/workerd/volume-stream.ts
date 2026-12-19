// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import { createHash, randomBytes } from "node:crypto";
import { networkInterfaces } from "node:os";
import { join, resolve } from "node:path";
import { Database } from "bun:sqlite";
import { volumeManager } from "../../native/examples/workerd/runtime/volumes.js";
import { connectVolume } from "../../native/examples/workerd/runtime/volume-peer.js";

import { providerControl } from "../../native/examples/workerd/runtime/provider-control.js";
import { Operation, encodeRequest, decodeResponse } from "../../native/examples/workerd/runtime/volume-control.js";

const temp = process.argv[2],
	provider = resolve("target/release/unkernel-remote-disk");
const id = () => randomBytes(32).toString("hex");
const owner = id(),
	instance = id(),
	disk = id(),
	node = id(),
	token = id(),
	apiToken = id();
const source = volumeManager(join(temp, "source"), provider),
	target = volumeManager(join(temp, "target"), provider);
const local = Object.values(networkInterfaces())
	.flat()
	.find((v) => v?.family === "IPv4" && /^100\./.test(v.address))?.address;
const ops: string[] = [];
const providerOps: string[] = [];
const api = Bun.serve({
	hostname: local ?? "127.0.0.1",
	port: 0,
	async fetch(req) {
		if (req.headers.get("authorization") !== "Bearer " + apiToken) return new Response(null, { status: 401 });
		if (new URL(req.url).pathname === "/v1/workspace-disks/control") {
			assert.equal(req.headers.get("content-type"),"application/protobuf");
			assert.equal(req.headers.get("x-unkernel-node"),node);
			return providerControl(req,(action, body) => {
				assert.equal(body.owner,owner);
				assert.equal(body.disk,disk);
				assert.equal(body.instance,instance);
				ops.push(body.op);
				providerOps.push(body.op);
				return source(action,body);
			});
		}
		if (new URL(req.url).pathname !== "/v1/workspace-disks") return Response.json({ id: node, keys: [] });
		const body = await req.json();
		ops.push(body.op);
		const reply = await source("peer", body);
		reply.headers.set("x-unkernel-disk-control","protobuf-v1");
		return reply;
	},
});
function port() {
	const server = Bun.listen({ hostname: "127.0.0.1", port: 0, socket: { data() {} } });
	const n = server.port;
	server.stop(true);
	return n;
}
const admin = port(),
	tls = port(),
	origin = "https://127.0.0.1:" + tls;
const config = join(temp, "Caddyfile");
await Bun.write(
	config,
	`{\n admin off\n auto_https off\n}\n${origin} {\n bind 127.0.0.1\n tls ${temp}/cert ${temp}/key\n reverse_proxy 127.0.0.1:${admin}\n}\n`,
);
const proxy = Bun.spawn(["caddy", "run", "--config", config], {
	stderr: "ignore",
	env: { ...process.env, XDG_DATA_HOME: temp, XDG_CONFIG_HOME: temp },
});
const database = join(temp, "gateway.sqlite");
const gateway = Bun.spawn(
	[
		resolve("target/release/unkernel-gateway"),
		"ssh-server",
		"--listen",
		"127.0.0.1:" + port(),
		"--admin-listen",
		"127.0.0.1:" + admin,
		"--api",
		api.url.origin,
		"--gateway-database",
		database,
		"--host-key",
		join(temp, "host"),
	],
	{
		env: {
			...process.env,
			UNKERNEL_WORKSPACE_ORIGIN: origin,
			UNKERNEL_ADMIN_TOKEN: id(),
			UNKERNEL_API_TOKEN: apiToken,
		},
		stderr: "pipe",
	},
);
const body = { owner, instance, disk },
	remote = { url: origin + "/v1/workspaces/volume-access", node, token };
try {
	let ready = false;
	for (let i = 0; i < 100; i++) {
		if (gateway.exitCode !== null) throw Error("test gateway failed to start");
		try {
			if ((await fetch(origin + "/v1/workspaces/volume-access/stream")).status < 500) {
				ready = true;
				break;
			}
		} catch {}
		await Bun.sleep(100);
	}
	assert(ready);
	const db = new Database(database);
	db.query("INSERT INTO ssh_workers(slot,identity,api,token) VALUES(?,?,?,?)").run(
		"test",
		node,
		api.url.origin,
		apiToken,
	);
	db.query(
		"INSERT INTO ssh_volume_links(token,seed,owner,node,disk,instance,slot) VALUES(?,?,?,?,?,?,'test')",
	).run(createHash("sha256").update(token).digest(), token, owner, node, disk, instance);
	assert.equal((await source("create", { ...body, gib: 1, name: "test" })).status, 204);
	const control = (payload: Uint8Array, capability = token) => fetch(remote.url, {
		method: "POST",
		headers: { Authorization: "Bearer " + capability, "Content-Type": "application/protobuf" },
		body: payload,
	});
	const binaryCall = async (operation: number, lease?: string) => {
		const reply = await control(encodeRequest({operation, lease, stream: operation === Operation.OPEN ? 1 : 0}));
		assert.equal(reply.status, 200);
		assert.equal(reply.headers.get("content-type"), "application/protobuf");
		return decodeResponse(new Uint8Array(await reply.arrayBuffer()));
	};
	assert.equal((await control(encodeRequest({operation: Operation.ATTACH}), id())).status, 401);
	assert.equal((await control(new Uint8Array([0xff]))).status, 400);
	assert.equal((await control(encodeRequest({operation: 99}))).status, 400);
	assert.equal((await control(new Uint8Array(4097))).status, 413);
	assert.equal(await binaryCall(Operation.ATTACH), undefined);
	const legacyReply = await fetch(remote.url, {
		method:"POST", headers:{Authorization:"Bearer "+token, "Content-Type":"application/json"},
		body:JSON.stringify({op:"attach"}),
	});
	assert.equal(legacyReply.status, 200);
	assert.equal(await legacyReply.json(), null);
	const descriptor = await binaryCall(Operation.OPEN);
	assert.equal(descriptor.size, 2 ** 30);
	assert.equal(descriptor.stream, 1);
	assert.match(descriptor.lease, /^[a-f0-9]{64}$/);
	assert.equal(await binaryCall(Operation.RENEW, descriptor.lease), undefined);
	assert.equal(await binaryCall(Operation.RELEASE, descriptor.lease), undefined);
	assert.equal((await target("attach", { ...body, remote })).status, 204);
	for (const mode of local ? ["direct", "relay"] : ["relay"]) {
		process.env.UNKERNEL_DISK_DIRECT = mode === "direct" ? "1" : "0";
		ops.length = 0;
		const opened = await target("open", { instance, disk, node });
		assert.equal(opened.status, 200, await opened.clone().text());
		const device = await opened.json();
		const client = await connectVolume(device.uri, device.token);
		const bytes = randomBytes(1024 * 1024);
		await client.binary("write", 0, bytes.length, bytes);
		await client.binary("flush", 0, 0);
		assert.deepEqual(await client.binary("read", 0, bytes.length), bytes);
		const blocks = await Promise.all([0, 1, 2, 3].map((i) => client.binary("read", i * 4096, 4096)));
		assert.deepEqual(Buffer.concat(blocks), bytes.subarray(0, 4 * 4096));
		const samples = [];
		for (let i = 0; i < 32; i++) {
			const start = performance.now();
			await client.binary("read", i * 4096, 4096);
			samples.push(performance.now() - start);
		}
		assert.equal(ops.includes("relay"), mode === "relay");
		assert(!ops.some((op) => ["read", "write", "flush"].includes(op)));
		console.log(mode, "4 KiB median ms", samples.sort((a, b) => a - b)[16].toFixed(2));
		client.close();
		assert.equal((await target("release", { instance, token: device.token })).status, 204);
	}
	// Revoke an active read stream at the gateway. No new guest control call is
	// needed for the periodic grant check to close the stream.
	const granted = await (await target("open", { instance, disk, node })).json();
	const active = await connectVolume(granted.uri, granted.token);
	await active.binary("read", 0, 4096);
	db.query("UPDATE ssh_volume_links SET revoked=unixepoch() WHERE seed=?").run(token);
	let closed = false;
	for (let attempt = 0; attempt < 25; attempt++) {
		try {
			await active.binary("read", 0, 4096);
		} catch {
			closed = true;
			break;
		}
		await Bun.sleep(1000);
	}
	assert(closed, "revoked stream remained usable");
	for (const op of ["attach","open","renew","release","relay"]) assert(providerOps.includes(op),op);
	assert.equal((await control(encodeRequest({operation: Operation.OPEN}))).status, 401);
	assert.equal(await binaryCall(Operation.DETACH), undefined);
	active.close();
	// The intentionally unclean test session stays fenced. Close its real
	// provider explicitly for teardown, without making the volume available.
	const stored = new Database(join(temp, "source", "volumes.sqlite"), { readonly: true });
	const lease = stored.query("SELECT lease FROM volumes WHERE id=?").get(disk).lease;
	stored.close();
	assert.equal((await source("peer", { ...body, op: "release", lease })).status, 204);
	assert.equal(
		(
			await fetch(remote.url, {
				method: "POST",
				headers: { authorization: "Bearer " + token, "content-type": "application/json" },
				body: JSON.stringify({ op: "renew", lease: id() }),
			})
		).status,
		401,
	);
	db.close();
} finally {
	gateway.kill();
	proxy.kill();
	api.stop(true);
	await Promise.all([gateway.exited, proxy.exited]);
}
