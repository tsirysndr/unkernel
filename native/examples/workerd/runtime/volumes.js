// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import { serveLease } from "./volume-stream.js";
import { connectVolume, listenVolume, peerCall } from "./volume-peer.js";
import { ReadCache } from "./volume-cache.js";
import { CHUNK } from "./volume-stream.js";
import { Database } from "bun:sqlite";
import { closeSync, fsyncSync, ftruncateSync, mkdirSync, openSync, rmSync, statfsSync, statSync, unlinkSync, writeSync } from "node:fs";
import { open } from "node:fs/promises";
import { randomBytes } from "node:crypto";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { createInterface } from "node:readline";
import { spawn } from "node:child_process";

const id = value => typeof value === "string" && /^[a-f0-9]{64}$/.test(value);
const empty = () => new Response(null, {status:204});
const fail = (status, error) => Response.json({error}, {status});

// Only the exact sparse image initialized by create-formatted may enter the
// guest's formatting path. A valid filesystem can coexist with a marker in
// its unused boot sector. Inspect locally, before issuing the writer token.
async function checkFormatMarker(path, row) {
	if (!row.filesystem || row.filesystem === "raw") return;
	const marker = Buffer.from(`UNKERNEL-EMPTY-V1 ${row.filesystem} ${row.id}`);
	const file = await open(path, "r");
	try {
		const header = Buffer.alloc(marker.length);
		if ((await file.read(header, 0, header.length, 0)).bytesRead !== header.length)
			throw Error("short volume header");
		if (!header.equals(marker)) return;
		if ((await file.stat()).size !== row.size) throw Error("volume size changed");
		// A sparse disk can be tens of GiB. Holes read as zero; check every
		// allocated byte. Fall back to a full scan if extent queries are unavailable.
		if (process.platform === "linux") {
			const helper = fileURLToPath(new URL("./check-volume-extents.py", import.meta.url));
			const proc = spawn("python3", ["-I", helper, String(marker.length), String(row.size)],
				{stdio:["ignore", "ignore", "ignore", file.fd]});
			const result = await new Promise(resolve => {
				proc.once("error", () => resolve(null));
				proc.once("exit", resolve);
			});
			if (result === 0) return;
			if (result === 1) throw Error("marked volume contains existing data");
		}
		const buffer = Buffer.alloc(2 * 1024 * 1024);
		const zero = Buffer.alloc(buffer.length);
		for (let offset = header.length; offset < row.size;) {
			const length = Math.min(buffer.length, row.size - offset);
			const {bytesRead} = await file.read(buffer, 0, length, offset);
			if (!bytesRead || !buffer.subarray(0, bytesRead).equals(zero.subarray(0, bytesRead)))
				throw Error("marked volume contains existing data");
			offset += bytesRead;
		}
	} finally { await file.close(); }
}

// Accessible only through the worker's private CAPACITY Unix socket. The SQL
// assignment survives worker restarts. A writer token survives unclean exits.
export function volumeManager(directory, executable) {
	mkdirSync(directory, {recursive:true, mode:0o700});
	const db = new Database(join(directory, "volumes.sqlite"));
	db.exec("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS volumes(id TEXT PRIMARY KEY, owner TEXT NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL, instance TEXT UNIQUE, lease TEXT)");
	const processes = new Map();
	const image = key => join(directory, key + ".raw");
	db.exec("CREATE TABLE IF NOT EXISTS remote_bindings(instance TEXT PRIMARY KEY,owner TEXT NOT NULL,disk TEXT NOT NULL,node TEXT NOT NULL,remote TEXT NOT NULL,state TEXT NOT NULL)");
	// Replace the original single-slot constraints without changing writer leases or disk files.
	db.transaction(() => {
		if (db.query("PRAGMA table_info(volumes)").all().some(c => c.name === "position")) return;
		db.exec(`ALTER TABLE volumes RENAME TO old_volumes;
			CREATE TABLE volumes(id TEXT PRIMARY KEY,owner TEXT NOT NULL,name TEXT NOT NULL,size INTEGER NOT NULL,instance TEXT,lease TEXT,position INTEGER NOT NULL DEFAULT 0);
			INSERT INTO volumes SELECT *,0 FROM old_volumes;
			DROP TABLE old_volumes;
			CREATE INDEX volumes_instance ON volumes(instance);
			ALTER TABLE remote_bindings RENAME TO old_bindings;
			CREATE TABLE remote_bindings(instance TEXT NOT NULL,owner TEXT NOT NULL,disk TEXT NOT NULL,node TEXT NOT NULL,remote TEXT NOT NULL,state TEXT NOT NULL,position INTEGER NOT NULL,PRIMARY KEY(instance,node,disk));
			INSERT INTO remote_bindings SELECT *,0 FROM old_bindings;
			DROP TABLE old_bindings;`);
	}).immediate();
	db.transaction(() => {
		for (const table of ["volumes","remote_bindings"]) {
			if (!db.query(`PRAGMA table_info(${table})`).all().some(c => c.name === "filesystem")) {
				db.exec(`ALTER TABLE ${table} ADD COLUMN filesystem TEXT NOT NULL DEFAULT 'raw'`);
			}
		}
		// A volume stored in a PostgreSQL database instead of a local raw file:
		// the connection URL, which the provider opens as <backing>#<volume id>.
		if (!db.query("PRAGMA table_info(volumes)").all().some(c => c.name === "backing")) {
			db.exec("ALTER TABLE volumes ADD COLUMN backing TEXT");
		}
	}).immediate();
	const source = row => row.backing ? row.backing + "#" + row.id : image(row.id);
	// A database volume keeps its clean blocks on the local SSD across
	// attachments, revalidated against the volume's generation on open.
	const cacheSize = process.env.UNKERNEL_VOLUME_PG_CACHE_SIZE || "256MiB";
	const blockCache = key => join(directory, "cache", key);
	const cacheArgs = row => row.backing && cacheSize !== "0"
		? ["--pg-cache-dir", blockCache(row.id), "--pg-cache-dir-size", cacheSize] : [];
	// Start the writer for one volume in attachment mode and learn its port.
	// The volume goes in through the environment: a database URL carries a password.
	async function startProvider(volume, token, extra = []) {
		const child = spawn(executable,["--write",...extra,"--attachment","--listen","127.0.0.1:0"],
			{env:{UKDISK_VOLUME:volume,UKDISK_ATTACHMENT_TOKEN:token,TOKIO_WORKER_THREADS:"2"},stdio:["ignore","pipe","inherit"]});
		const exited = new Promise(resolve => {
			child.once("error", () => resolve(false));
			child.once("exit", code => resolve(code === 0));
		});
		const lines = createInterface({input:child.stdout});
		const port = await Promise.race([new Promise(resolve => lines.once("line",resolve)),exited.then(() => null)]);
		lines.close();
		if (!port || !/^\d+$/.test(port)) return null;
		return {child, exited, uri:"ukdisk://127.0.0.1:"+port};
	}
	const assignments = db.query(`SELECT id AS disk,'' AS node,position,filesystem FROM volumes WHERE instance=$instance
		UNION ALL SELECT disk,node,position,filesystem FROM remote_bindings WHERE instance=$instance ORDER BY position,node,disk`);
	const disksFor = instance => assignments.all({$instance:instance});
	const nextPosition = instance => (disksFor(instance).at(-1)?.position ?? -1) + 1;
	const connections=new Map();
	const peers = new Map();
	// A read cache per remote disk, kept across the guest's restarts and
	// dropped when the disk leaves this instance. The guest is its only writer.
	const cacheLimit = Number(process.env.UNKERNEL_VOLUME_READ_CACHE_MIB ?? 256) * 2**20;
	const caches = new Map();
	const cacheFor = (key, size) => {
		if (!(cacheLimit > 0)) return undefined;
		let cache = caches.get(key);
		if (!cache || cache.size !== size) { cache = new ReadCache(size, CHUNK, cacheLimit); caches.set(key, cache); }
		return cache;
	};
	async function manage(action, body, providerOnly=false) {
		const {owner, instance, disk} = body;
		if (!providerOnly && action!=="peer" && id(instance)) {
			const rows = disksFor(instance);
			if (action === "assignments") return Response.json(rows.map(({disk,node,filesystem}) => filesystem === "raw" ? {disk,node} : {disk,node,filesystem}));
			if (action === "retire" && !body.single) {
				// Refuse before changing any local assignment with a live or fenced writer.
				if (db.query("SELECT 1 FROM volumes WHERE instance=? AND lease IS NOT NULL").get(instance))
					return fail(409,"volume requires recovery");
				for (const row of rows) {
					const result = await manage("retire",{instance,...row,single:true});
					if (!result.ok) return result;
				}
				return empty();
			}
			const active = connections.get(body.token);
			if (action === "release" && active && active.instance !== instance) return fail(409,"writer changed");
			const selected = action === "release" ? active : body.remote ? {disk,node:body.remote.node}
				: body.node !== undefined ? body : action === "open" && !disk && rows.length === 1 ? rows[0] : null;
			if (action === "open" && !disk && rows.length > 1) return fail(409,"select a disk");
			if (selected?.node) {
				const binding = db.query("SELECT * FROM remote_bindings WHERE instance=? AND node=? AND disk=?").get(instance,selected.node,selected.disk);
				if (binding && owner && owner !== binding.owner) return fail(409,"disk owner changed");
				if (!binding && action !== "attach") return fail(409,"unknown remote binding");
				if (!binding) {
					if(!id(owner)||!id(disk)||!id(body.remote.token)||new URL(body.remote.url).protocol!=="https:") return fail(400,"invalid disk capability");
					const filesystem = body.filesystem ?? "raw";
					if (!["raw","btrfs","zfs","ufs","ffs"].includes(filesystem)) return fail(400,"invalid filesystem");
					db.query("INSERT INTO remote_bindings(instance,owner,disk,node,remote,state,position,filesystem) VALUES(?,?,?,?,?,'pending',?,?)").run(instance,owner,disk,body.remote.node,JSON.stringify(body.remote),nextPosition(instance),filesystem);
				}
				const remote=binding ? JSON.parse(binding.remote) : body.remote;
				try {
					if (action==="attach") {
						await peerCall(remote,{op:"attach"});
						db.query("UPDATE remote_bindings SET state='attached' WHERE instance=? AND node=? AND disk=?").run(instance,selected.node,selected.disk);
					} else if (action==="open") {
						if(binding.state!=="attached") return fail(409,"attachment incomplete");
						const opened=await peerCall(remote,{op:"open",stream:1});
						let conn;
						try {conn=await listenVolume(remote,opened,cacheFor(selected.node+"/"+selected.disk,opened.size));}
						catch(error) {
							// No endpoint was handed to the guest and no guest I/O was issued.
							await peerCall(remote,{op:"release",lease:opened.lease});
							throw error;
						}
						connections.set(conn.token,Object.assign(conn,{instance,node:selected.node,disk:selected.disk}));
						return Response.json({uri:conn.uri,token:conn.token});
					} else if (action==="release") {
						const conn=connections.get(body.token);
						if (!conn || !await conn.finished) return fail(409,"writer release unconfirmed");
						await peerCall(remote,{op:"release",lease:conn.lease}); connections.delete(body.token);
					} else if (action==="detach"||action==="retire") {
						await peerCall(remote,{op:"detach"});
						caches.delete(selected.node+"/"+selected.disk);
						db.query("DELETE FROM remote_bindings WHERE instance=? AND node=? AND disk=?").run(instance,selected.node,selected.disk);
					} else return fail(400,"invalid remote operation");
					return empty();
				} catch(error) {
					// A definitive refusal never acquired an assignment. An ambiguous timeout stays fenced.
					if(action==="attach" && !binding && [404,409].includes(error.status))
						db.query("DELETE FROM remote_bindings WHERE instance=? AND node=? AND disk=? AND state='pending'").run(instance,selected.node,selected.disk);
					return fail(error.status || 503,"remote storage unavailable");
				}
			}
		}
		if (action === "peer") {
			const row=db.query("SELECT * FROM volumes WHERE owner=? AND id=?").get(owner,disk);
			if (!row || !id(instance)) return fail(404,"unknown volume");
			if (body.op === "attach") return manage("attach",body,true);
			if (row.instance!==instance) return body.op==="detach" ? empty() : fail(409,"volume assignment changed");
			if (body.op==="detach") return manage("detach",body,true);
			if (body.op==="open") {
				const opened=await manage("open",body,true);
				if (!opened.ok) return opened;
				const {uri,token}=await opened.json();
				const peer=await connectVolume(uri,token);
				peers.set(token,peer);
				if (body.stream===1) {
					peer.stream=serveLease(peer,peer.size);
					return Response.json({lease:token,size:peer.size,stream:1,direct:await peer.stream.direct(body.bind)});
				}
				return Response.json({lease:token,size:peer.size});
			}
			const peer=peers.get(body.lease);
			if (!peer || row.lease!==body.lease) return fail(409,"volume requires recovery");
			if (body.op==="renew") return peer.stream?.renew() ? empty() : fail(409,"stream expired");
			if (body.op==="relay") {
				if (!peer.stream) return fail(409,"stream unavailable");
				await peer.stream.relay(body.url,body.ticket);
				return empty();
			}
			if (body.op==="release") {
				await peer.stream?.finish();
				await peer.request("flush",0,0);
				peer.close();
				peers.delete(body.lease);
				return manage("release",{instance,token:body.lease},true);
			}
			if (peer.stream || !["read","write","flush"].includes(body.op)) return fail(400,"invalid operation");
			const {offset,length}=body;
			if (!Number.isSafeInteger(offset)||!Number.isInteger(length)||offset<0||length<0||length>262144||offset>row.size-length ||
				(body.op==="flush" && (offset||length))) return fail(400,"invalid range");
			const data=body.op==="write" && typeof body.data==="string" ? Buffer.from(body.data,"base64") : null;
			if (body.op==="write" && data?.length!==length) return fail(400,"invalid payload");
			return Response.json(await peer.request(body.op,offset,length,data));
		}
		if (action === "open") {
			if (!id(instance)) return fail(400, "invalid instance");
			const row = db.query("SELECT id,lease,filesystem,size,backing FROM volumes WHERE instance=? AND (? IS NULL OR id=?)").get(instance,disk ?? null,disk ?? null);
			if (!row) return disk ? fail(409,"disk assignment changed") : empty();
			const token = randomBytes(32).toString("hex");
			if (!db.query("UPDATE volumes SET lease=? WHERE id=? AND instance=? AND lease IS NULL").run(token,row.id,instance).changes)
				return fail(409,"volume requires recovery");
			// A database volume is written only through this manager's leases, so
			// its marker, written at creation, is trusted as is.
			if (!row.backing) try {
				await checkFormatMarker(image(row.id), row);
			} catch {
				// No writer has been started or given this lease.
				db.query("UPDATE volumes SET lease=NULL WHERE id=? AND lease=?").run(row.id,token);
				return fail(409,"could not verify blank volume; automatic formatting refused");
			}
			const provider = await startProvider(source(row), token, cacheArgs(row));
			if (!provider) return fail(503,"provider failed to start");
			const {child, exited} = provider;
			processes.set(token,{exited, child});
			void exited.then(() => { const process = processes.get(token); if (process) process.finished = true; });
			return Response.json({uri:provider.uri,token});
		}
		if (action === "release") {
			const handle = processes.get(body.token);
			if (!handle || !id(instance) || !await handle.exited) return fail(409,"writer release unconfirmed");
			processes.delete(body.token);
			return db.query("UPDATE volumes SET lease=NULL WHERE instance=? AND lease=?").run(instance,body.token).changes ? empty() : fail(409,"writer changed");
		}
		if (action === "retire") {
			if (!id(instance)) return fail(400,"invalid instance");
			const row = db.query("SELECT lease FROM volumes WHERE instance=? AND id=?").get(instance,disk);
			if (row?.lease) return fail(409,"volume requires recovery");
			db.query("UPDATE volumes SET instance=NULL WHERE instance=? AND id=? AND lease IS NULL").run(instance,disk);
			return empty();
		}
		if (!id(owner)) return fail(400,"invalid owner");
		if (action === "list") {
			const disks = db.query("SELECT * FROM volumes WHERE owner=? ORDER BY name,id").all(owner).map(row => ({
				id:row.id,name:row.name,size:row.size,instance:row.instance,filesystem:row.filesystem,
				...(row.backing ? {backend:"postgres"} : {}),
				state:row.lease ? (processes.has(row.lease) && !processes.get(row.lease).finished ? "in use" : "recovery required") : row.instance ? "attached" : "available"
			}));
			return Response.json(body.include_formats ? {disks, formats:["btrfs","zfs","ufs","ffs"]} : disks);
		}
		if (!id(disk)) return fail(400,"invalid disk");
		if (action === "create" || action === "create-formatted") {
			const filesystem = body.filesystem ?? "raw";
			if (!(action === "create" ? ["raw"] : ["btrfs","zfs","ufs","ffs"]).includes(filesystem)) return fail(422,"unknown filesystem");
			if (typeof body.name !== "string" || !body.name.trim() || body.name.length > 80 || !Number.isInteger(body.gib) || body.gib < 1 || body.gib > 32)
				return fail(422,"choose a name and a size from 1 to 32 GiB");
			const backing = body.backing ?? null;
			if (backing !== null && (typeof backing !== "string" || !/^postgres(ql)?:\/\/[^#]+$/.test(backing)))
				return fail(422,"backing must be a postgres:// URL without a fragment");
			const size = body.gib * 2**30;
			const existing = db.query("SELECT owner,name,size,filesystem,backing FROM volumes WHERE id=?").get(disk);
			if (existing) return existing.owner === owner && existing.name === body.name.trim() && existing.size === size && existing.filesystem === filesystem && existing.backing === backing ? empty() : fail(409,"creation request changed");
			if (db.query("SELECT count(*) AS n FROM volumes WHERE owner=?").get(owner).n >= 8) return fail(429,"disk limit reached");
			if (backing !== null) {
				// The provider creates the volume in the database; the marker that
				// selects the guest's formatting path goes in through a short lease.
				const token = randomBytes(32).toString("hex");
				const provider = await startProvider(backing + "#" + disk, token, ["--create-size", String(size)]);
				if (!provider) return fail(503,"could not create the database volume");
				try {
					const peer = await connectVolume(provider.uri, token);
					try {
						if (peer.size !== size) throw Error("volume size mismatch");
						if (filesystem !== "raw") {
							const marker = Buffer.from(`UNKERNEL-EMPTY-V1 ${filesystem} ${disk}`);
							await peer.binary("write",0,marker.length,marker);
						}
						await peer.binary("flush",0,0);
					} finally { peer.close(); }
					if (!await provider.exited) throw Error("provider failed");
				} catch {
					provider.child.kill();
					return fail(503,"could not initialize the database volume");
				}
				db.query("INSERT INTO volumes(id,owner,name,size,filesystem,backing) VALUES(?,?,?,?,?,?)").run(disk,owner,body.name.trim(),size,filesystem,backing);
				return empty();
			}
			return db.transaction(() => {
				// Account for unwritten portions of existing sparse files too.
				const fs = statfsSync(directory);
				let available = fs.bavail * fs.bsize - 2**30;
				for (const existing of db.query("SELECT id,size FROM volumes WHERE backing IS NULL").all())
					available -= Math.max(0, existing.size - statSync(image(existing.id)).blocks * 512);
				if (size > available) return fail(507,"insufficient space on the disk worker");
				const fd = openSync(image(disk),"wx",0o600);
				try {
					ftruncateSync(fd,size);
					if (filesystem !== "raw") {
						const marker = Buffer.from(`UNKERNEL-EMPTY-V1 ${filesystem} ${disk}`);
						if (writeSync(fd,marker) !== marker.length) throw new Error("incomplete volume marker");
					}
					fsyncSync(fd);
					db.query("INSERT INTO volumes(id,owner,name,size,filesystem) VALUES(?,?,?,?,?)").run(disk,owner,body.name.trim(),size,filesystem);
				} catch (error) {
					unlinkSync(image(disk));
					throw error;
				} finally { closeSync(fd); }
				return empty();
			}).immediate();
		}
		const row = db.query("SELECT * FROM volumes WHERE id=? AND owner=?").get(disk,owner);
		if (!row) return fail(404,"unknown volume");
		if (action === "delete") {
			if (row.instance || row.lease) return fail(409,"detach the volume first");
			return db.transaction(() => {
				if (!db.query("DELETE FROM volumes WHERE id=? AND owner=? AND instance IS NULL AND lease IS NULL").run(disk,owner).changes)
					return fail(409,"volume changed");
				// A database volume's rows stay in PostgreSQL for the administrator.
				if (!row.backing) unlinkSync(image(disk));
				else rmSync(blockCache(disk), {recursive: true, force: true});
				return empty();
			}).immediate();
		}
		if (!id(instance)) return fail(400,"invalid instance");
		if (action === "attach" && !row.lease) {
			if (row.instance === instance) return empty();
			if (db.query("UPDATE OR IGNORE volumes SET instance=?,position=? WHERE id=? AND owner=? AND instance IS NULL AND lease IS NULL").run(instance,nextPosition(instance),disk,owner).changes) return empty();
		}
		if (action === "detach" && db.query("UPDATE volumes SET instance=NULL WHERE id=? AND owner=? AND instance=? AND lease IS NULL").run(disk,owner,instance).changes) return empty();
		return fail(409,"volume busy or recovery required");
	}
	return manage;
}
