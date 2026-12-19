// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import { providerControl } from "./provider-control.js";
import { volumeManager } from "./volumes.js";
import { availableParallelism } from "node:os";
import { createReadStream } from "node:fs";
import { rm, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { execFile } from "node:child_process";
import { join, dirname } from "node:path";

function exec(file, args, options) {
	return new Promise((resolve, reject) => execFile(file, args, options, (error, stdout) => error ? reject(error) : resolve(stdout)));
}
async function indexImages(directory, destination, system) {
	const config = process.env.UNKERNEL_WORKERD_REMOTE_DISKS
		? await Bun.file(process.env.UNKERNEL_WORKERD_REMOTE_DISKS).json() : {};
	const { images = {}, writable = {} } = config;
	const used = new Set();
	function endpoint(uri) {
		if (typeof uri !== "string" || !/^ukdisk:\/\/(?:[a-z0-9.-]+|\[[0-9a-f:]+\]):[0-9]+$/i.test(uri))
			throw Error("expected ukdisk://HOST:PORT");
		const url = new URL(uri);
		if (!Number(url.port) || Number(url.port) > 65535) throw Error("invalid remote disk port");
		return "ukdisk://" + url.hostname.toLowerCase() + ":" + Number(url.port);
	}
	for (const descriptor of Object.values(images)) {
		if (system === "zircon" || !/^[a-f0-9]{64}$/.test(descriptor.digest))
			throw Error("remote block image requires a SHA-256 digest and a disk-based guest");
		descriptor.uri = endpoint(descriptor.uri);
		used.add(descriptor.uri);
	}
	for (const [instance, uri] of Object.entries(writable)) {
		const address = endpoint(uri);
		if (system === "zircon" || !/^[a-f0-9]{64}$/.test(instance) || used.has(address))
			throw Error("writable export requires a unique endpoint and sandbox instance ID");
		writable[instance] = address;
		used.add(address);
	}
	async function image(path) {
		const hash = createHash("sha256");
		for await (const part of createReadStream(join(directory, path))) hash.update(part);
		return {path, digest: hash.digest("hex")};
	}
	const catalog = {};
	if (system === "linux") {
		for (const guest of "alpine debian nixos ubuntu fedora alma rocky arch gentoo opensuse slackware codex claude opencode kiro hermes openclaw".split(" ")) {
			if (Object.hasOwn(images, guest)) {
				catalog[guest] = { system, digest: images[guest].digest, uri: images[guest].uri };
				continue;
			}
			for (const path of [guest + ".erofs", "profiles/" + guest + ".erofs"]) {
				if (await Bun.file(join(directory, path)).exists()) {
					catalog[guest] = {...await image(path), system};
					break;
				}
			}
		}
	} else {
		const root = {xnu: "root-apfs.img", zircon: "debian.zbi"}[system] ?? system + ".img";
		catalog[system] = Object.hasOwn(images, system)
			? {system, uri: images[system].uri, digest: images[system].digest}
			: {...await image(root), system};
		if (system === "xnu") {
			const uuid = (await Bun.file(join(directory, root + ".uuid")).text()).trim().toUpperCase();
			if (!/^[0-9A-F]{8}(?:-[0-9A-F]{4}){3}-[0-9A-F]{12}$/.test(uuid)) throw Error("invalid XNU UUID");
			Object.assign(catalog.xnu, {uuid, kexts: await image("kexts.kwkc")});
		}
	}
	if (Object.keys(images).some(name => !Object.hasOwn(catalog, name))) throw Error("unknown remote image profile");
	await writeFile(join(dirname(destination), "writable-disks.json"), JSON.stringify(writable));
	if (!Object.keys(catalog).length) throw Error("No installed guest images in " + directory);
	await writeFile(destination, JSON.stringify(catalog));
}

async function resources(dir) {
	let memory;
	if (process.platform === "darwin") {
		const stdout = await exec("/usr/bin/vm_stat", [], {timeout:3000});
		const page = Number(stdout.match(/page size of (\d+) bytes/)[1]);
		memory = page * [...stdout.matchAll(/^Pages (?:free|inactive|speculative):\s+(\d+)/gm)].reduce((n, m) => n + Number(m[1]), 0);
	} else {
		memory = Number((await Bun.file("/proc/meminfo").text()).match(/^MemAvailable:\s+(\d+)/m)[1]) * 1024;
	}
	const stdout = await exec("df", ["-Pk", dir], {timeout:3000, env:{...process.env, LC_ALL:"C"}});
	const diskBytes = Number(stdout.trimEnd().split("\n").at(-1).match(/\s(\d+)\s+\d+%\s/)[1]) * 1024;
	return {cpus: availableParallelism(), memory_bytes: memory, disk_bytes: diskBytes};
}

const [mode, ...args] = process.argv.slice(2);
if (mode === "images") await indexImages(...args);
else if (mode === "resources" || mode === "enroll") {
	const [unix, directory, parent] = args;
	const volumes = mode === "resources" && process.env.UNKERNEL_WORKERD_VOLUME_PROVIDER && volumeManager(join(dirname(directory), "volumes"), process.env.UNKERNEL_WORKERD_VOLUME_PROVIDER);
	const server = Bun.serve({unix, async fetch(req) {
		const path = new URL(req.url).pathname;
		try {
			if (volumes && req.method === "POST" && path === "/volumes/peer-control") return await providerControl(req,volumes);
			if (volumes && req.method === "POST" && path.startsWith("/volumes/")) return await volumes(path.slice(9), await req.json());
			if (req.method === "GET" && mode === "resources" && path === "/resources") return Response.json(await resources(directory));
			const ids = /^\/([a-f0-9]{64})\/([a-f0-9]{64})$/.exec(path);
			if (req.method === "GET" && mode === "enroll" && ids) {
				const stdout = await exec("ssh", ["-T","-o","BatchMode=yes","-o","StrictHostKeyChecking=yes","--",process.env.UNKERNEL_WORKERD_ENROLL_SSH,"enroll",ids[1],ids[2]], {timeout:20000});
				return Response.json(JSON.parse(stdout));
			}
			return new Response(null, {status:404});
		} catch { return new Response(null, {status:503}); }
	}});
	const finish = async () => {
		await server.stop(true);
		await rm(unix, {force:true});
		if (mode === "resources") await import("node:fs/promises").then(fs => fs.rmdir(dirname(unix))).catch(() => {});
		process.exit(0);
	};
	process.once("SIGTERM", finish);
	setInterval(() => { if (process.ppid !== Number(parent)) void finish(); }, 1000);
} else throw Error("Unknown worker helper mode");
