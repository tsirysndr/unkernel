// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import { connect } from "node:net";
import { once } from "node:events";

// The native provider retains the file lock and implements durable flushes.
// One in-flight operation per lease; never replay a partially acknowledged write.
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
		let busy = false;
		return {size, async request(op,offset,length,data) {
			if (busy || socket.destroyed) throw Error("volume connection unavailable");
			busy=true;
			try {
				socket.setTimeout(30000);
				const frame=Buffer.alloc(13);
				frame[0]={read:1,write:2,flush:3}[op];
				frame.writeBigUInt64BE(BigInt(offset),1);
				frame.writeUInt32BE(length,9);
				socket.write(data ? Buffer.concat([frame,data]) : frame);
				if ((await read(1))[0]) throw Error("disk operation failed");
				return op==="read" ? (await read(length)).toString("base64") : null;
			} catch (error) {socket.destroy();throw error;}
			finally {socket.setTimeout(0);busy=false;}
		}, close(){socket.end();}};
	} catch (error) {socket.destroy();throw error;}
}

// A guest receives the same loopback UKDISK endpoint for local and remote storage.
// Only the worker holds the gateway capability. The provider can stay behind NAT.
import { createServer } from "node:net";
import { randomBytes } from "node:crypto";
export async function peerCall(remote, body) {
	const res=await fetch(remote.url,{method:"POST",redirect:"error",signal:AbortSignal.timeout(30000),
		headers:{Authorization:"Bearer "+remote.token,"Content-Type":"application/json"},body:JSON.stringify(body)});
	if (!res.ok) throw Object.assign(Error("storage worker rejected "+body.op),{status:res.status});
	return res.json();
}

export async function listenVolume(remote,{size,lease}) {
	if (!Number.isSafeInteger(size) || size<=0 || size%512 || !/^[a-f0-9]{64}$/.test(lease)) throw Error("invalid volume");
	const token=randomBytes(32).toString("hex");
	let resolve;
	const finished=new Promise(done=>{resolve=done;});
	let claimed=false;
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
			for (;;) {
				const header=await next(13);
				if (!header) {clean=true;break;}
				const op=["","read","write","flush"][header[0]], start=Number(header.readBigUInt64BE(1)), total=header.readUInt32BE(9);
				if (!op || !Number.isSafeInteger(start)||start>size-total||total>1048576||(op==="flush"&&(start||total))) throw Error("invalid frame");
				const payload=op==="write"?await next(total):null;
				if (op==="write" && !payload) throw Error("short write");
				const reply=[Buffer.alloc(1)];
				for (let i=0;i<total || (!i && op==="flush");i+=262144) {
					const length=Math.min(262144,total-i);
					const data=await peerCall(remote,{op,lease,offset:start+i,length,data:payload?.subarray(i,i+length).toString("base64")});
					if(op==="read"){const chunk=Buffer.from(data,"base64");if(chunk.length!==length) throw Error("short read");reply.push(chunk);}
					if(op==="flush") break;
				}
				if (!socket.write(Buffer.concat(reply))) await once(socket,"drain");
			}
		} catch {socket.destroy();}
		finally {socket.end();if(accepted)resolve(clean);}
	});
	server.listen(0,"127.0.0.1");
	await once(server,"listening");
	const timer=setTimeout(()=>{server.close();resolve(false);},30000);
	return {token,uri:"ukdisk://127.0.0.1:"+server.address().port,finished,lease};
}
