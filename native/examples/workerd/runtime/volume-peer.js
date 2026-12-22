// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import { connect } from "node:net";
import { CHUNK, openStream } from "./volume-stream.js";
import { Operation, encodeRequest, decodeResponse } from "./volume-control.js";
import { once } from "node:events";

// The native provider retains the file lock and implements durable flushes.
// Replies retain wire order. Never replay a partially acknowledged write.
export async function connectVolume(uri, token) {
	const socket = connect(Number(new URL(uri).port), "127.0.0.1");
	socket.setNoDelay(true);
	const stream = socket.iterator({destroyOnReturn:false});
	let buffered = Buffer.alloc(0);
	async function read(length) {
		const result = Buffer.alloc(length);
		for (let i=0; i<length;) {
			if (!buffered.length) {
				const chunk = await stream.next();
				if (chunk.done) throw Error("provider disconnected");
				buffered = chunk.value;
			}
			const n = buffered.copy(result,i);
			buffered = buffered.subarray(n);
			i += n;
		}
		return result;
	}
	function timeout() { socket.destroy(Error("provider timed out")); }
	try {
		socket.setTimeout(30000,timeout);
		await once(socket,"connect");
		socket.write(Buffer.concat([Buffer.from(token),Buffer.from("UKDISK01"),Buffer.from([1])]));
		const hello = await read(17);
		if (hello.toString("ascii",0,8)!=="UKDISK01" || hello[8]) throw Error("provider refused attachment");
		const size = Number(hello.readBigUInt64BE(9));
		socket.setTimeout(0);
		let replies=Promise.resolve(),pending=0;
		function binary(op,offset,length,data) {
			if (pending>=4 || socket.destroyed) return Promise.reject(Error("volume connection unavailable"));
			pending++;
			const frame=Buffer.alloc(13);
			frame[0]={read:1,write:2,flush:3}[op];
			frame.writeBigUInt64BE(BigInt(offset),1);
			frame.writeUInt32BE(length,9);
			socket.setTimeout(30000);
			socket.write(data ? Buffer.concat([frame,data]) : frame);
			const result=replies.then(async()=>{
				if ((await read(1))[0]) throw Error("disk operation failed");
				return op==="read" ? read(length) : null;
			}).catch(error=>{socket.destroy();throw error;}).finally(()=>{if (!--pending) socket.setTimeout(0);});
			replies=result.catch(()=>{});
			return result;
		}
		return {size,binary,async request(...args){return (await binary(...args))?.toString("base64") ?? null;},close(){socket.end();}};
	} catch (error) {socket.destroy();throw error;}
}

// A guest receives the same loopback UKDISK endpoint for local and remote storage.
// Only the worker holds the gateway capability. The provider can stay behind NAT.
import { createServer } from "node:net";
import { randomBytes } from "node:crypto";
const protobuf = "application/protobuf";
// Negotiate on the first ordinary JSON call. Old gateways ignore Accept.
// Bind the hint to the endpoint, since each lease reloads its capability.
// Bound the cache for long-lived workers that serve many private endpoints.
const protobufEndpoints = new Set();
export async function peerCall(remote, body) {
	const operation = Operation[body.op.toUpperCase()];
	const binary = operation > 0 && protobufEndpoints.has(remote.url);
	const headers = {Authorization:"Bearer "+remote.token, "Content-Type":binary ? protobuf : "application/json"};
	if (operation > 0) headers.Accept = protobuf;
	const payload = binary ? encodeRequest({operation, lease:body.lease, stream:body.stream}) : JSON.stringify(body);
	const res = await fetch(remote.url,{method:"POST",redirect:"error",signal:AbortSignal.timeout(body.op === "renew" ? 6000 : 30000),headers,body:payload});
	if (!res.ok) {
		if (res.status === 415) protobufEndpoints.delete(remote.url);
		throw Object.assign(Error("storage worker rejected "+body.op),{status:res.status});
	}
	if (operation > 0 && res.headers.get("content-type")?.split(";")[0].trim().toLowerCase() === protobuf) {
		const opened = decodeResponse(new Uint8Array(await res.arrayBuffer()));
		if (!protobufEndpoints.has(remote.url)) {
			if (protobufEndpoints.size >= 128) protobufEndpoints.delete(protobufEndpoints.values().next().value);
			protobufEndpoints.add(remote.url);
		}
		return opened ?? null;
	}
	return res.json();
}

/** Requests the stream may carry at once; the provider closes it beyond this. */
const WINDOW = 4;
/** Chunks fetched ahead of a sequential reader at most: 2 MiB. */
const READAHEAD_MAX = 8;

/**
 * Serve a guest's native disk connection from a remote provider's stream.
 * `cache`, a ReadCache for this disk, turns repeated and sequential reads
 * into memory hits and fetches ahead with the stream's spare request slots.
 */
export async function listenVolume(remote,opened,cache) {
	const {size,lease}=opened;
	if (!Number.isSafeInteger(size) || size<=0 || size%512 || !/^[a-f0-9]{64}$/.test(lease)) throw Error("invalid volume");
	const binary=await openStream(remote,opened,peerCall);
	const token=randomBytes(32).toString("hex");
	let resolve;
	const finished=new Promise(done=>{resolve=done;});
	let claimed=false, timer;
	const server=createServer(async socket=>{
		let bytes=Buffer.alloc(0);
		const stream=socket.iterator({destroyOnReturn:false});
		async function next(n) {
			const out=Buffer.alloc(n);
			for (let i=0;i<n;) {
				if (!bytes.length) {const chunk=await stream.next();if(chunk.done){if(!i)return null;throw Error("short frame");}bytes=chunk.value;}
				const count=bytes.copy(out,i);i+=count;bytes=bytes.subarray(count);
			}
			return out;
		}
		let accepted=false,clean=false;
		try {
			socket.setTimeout(3000,()=>socket.destroy());
			if ((await next(64))?.toString()!==token || claimed) return;
			claimed=accepted=true;clearTimeout(timer);server.close();
			if (!(await next(9))?.equals(Buffer.from("UKDISK01\x01","binary"))) return;
			socket.setTimeout(0);
			const greeting=Buffer.alloc(17);greeting.write("UKDISK01");greeting.writeBigUInt64BE(BigInt(size),9);socket.write(greeting);
			let sent=Promise.resolve(),inFlight=0,failed=false;
			const prefetching=new Set();
			const fetch=(offset,length)=>binary.request("read",offset,length);
			async function send(parts) {
				if (!socket.write(Buffer.concat([Buffer.alloc(1),...parts]))) await once(socket,"drain");
			}
			for (;;) {
				const header=await next(13);
				if (!header) {await sent;clean=!failed;break;}
				const op=["","read","write","flush"][header[0]], start=Number(header.readBigUInt64BE(1)), total=header.readUInt32BE(9);
				if (!op || !Number.isSafeInteger(start)||start>size-total||total>1048576||(op==="flush"&&(start||total))) throw Error("invalid frame");
				const payload=op==="write"?await next(total):null;
				if (op==="write" && !payload) throw Error("short write");
				if(binary && op==="read" && cache) {
					// Whole aligned chunks go through the cache: a hit costs no round
					// trip, a miss fetches the chunk once for every reader of it.
					// A read may span one chunk more than the window holds: the cache
					// then fetches in window-sized slices, so reserve at most a window.
					const count=cache.missing(start,total,WINDOW);
					while(inFlight+count>WINDOW) await Promise.race([sent, ...prefetching]);
					if(failed) throw Error("disk stream failed");
					inFlight+=count;
					const data=cache.read(start,total,fetch,WINDOW).finally(()=>{inFlight-=count;});
					sent=Promise.all([sent,data]).then(([,bytes])=>send([bytes])).catch(()=>{
						failed=true;socket.destroy();
					});
					// Fetch ahead with what the window has left; demand reads keep two slots.
					for(const index of cache.readahead(start,total,READAHEAD_MAX)) {
						if(inFlight>=WINDOW-2) break;
						inFlight++;
						const job=cache.fetch(index,fetch).catch(()=>{}).finally(()=>{inFlight--;prefetching.delete(job);});
						prefetching.add(job);
					}
					continue;
				}
				if(binary && op==="read") {
					const count=Math.ceil(total/CHUNK);
					if(inFlight+count>WINDOW) await sent;
					if(failed) throw Error("disk stream failed");
					inFlight+=count;
					const chunks=[];
					for(let i=0;i<total;i+=CHUNK) chunks.push(binary.request(op,start+i,Math.min(CHUNK,total-i)));
					const data=Promise.all(chunks);
					sent=Promise.all([sent,data]).then(([,parts])=>send(parts)).catch(()=>{
						failed=true;socket.destroy();
					}).finally(()=>{inFlight-=count;});
					if (!count || inFlight===WINDOW) await sent;
					continue;
				}
				await sent;
				while(prefetching.size) await Promise.race(prefetching);
				if(failed) throw Error("disk stream failed");
				if(binary){
					await binary.request(op,start,total,payload);
					if(op==="write" && cache) cache.patch(start,payload);
					await send([]);
					continue;
				}
				const reply=[];
				for (let i=0;i<total || (!i && op==="flush");i+=CHUNK) {
					const length=Math.min(CHUNK,total-i);
					const data=await peerCall(remote,{op,lease,offset:start+i,length,data:payload?.subarray(i,i+length).toString("base64")});
					if(op==="read"){const chunk=Buffer.from(data,"base64");if(chunk.length!==length) throw Error("short read");reply.push(chunk);}
					if(op==="flush") break;
				}
				await send(reply);
			}
		} catch {socket.destroy();}
		finally {socket.end();if(accepted){binary?.close();resolve(clean);}}
	});
	// A listener belongs to one attachment. Release its stream on bind failure
	// and keep a later server error from becoming an uncaught process error.
	function abandon() {
		if (claimed) return;
		claimed=true;
		clearTimeout(timer);
		if (server.listening) server.close();
		binary?.close();
		resolve(false);
	}
	server.on("error",abandon);
	try {
		server.listen(0,"127.0.0.1");
		await once(server,"listening");
	} catch (error) {
		abandon();
		throw error;
	}
	timer=setTimeout(abandon,30000);
	return {token,uri:"ukdisk://127.0.0.1:"+server.address().port,finished,lease,transport:binary?.transport ?? "legacy"};
}
