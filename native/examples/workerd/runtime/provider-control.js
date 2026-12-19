// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import { Operation, decodeProviderRequest, encodeResponse } from "./volume-control.js";

const operations = new Map(Object.entries(Operation).filter(([, n]) => n > 0).map(([name,n]) => [n,name.toLowerCase()]));
const identity = value => /^[a-f0-9]{64}$/.test(value);
export async function providerControl(req, volumes) {
	if (req.headers.get("content-type") !== "application/protobuf") return new Response(null,{status:415});
	const reader = req.body?.getReader();
	if (!reader) return new Response(null,{status:400});
	const bytes = new Uint8Array(4096);
	let length = 0;
	for (;;) {
		const {value,done} = await reader.read();
		if (done) break;
		if (length + value.length > bytes.length) {
			await reader.cancel();
			return new Response(null,{status:413});
		}
		bytes.set(value,length);
		length += value.length;
	}
	let body;
	try {
		const {owner,disk,instance,bind,control,relay} = decodeProviderRequest(bytes.subarray(0,length));
		if (![owner,disk,instance].every(identity) || Boolean(control) === Boolean(relay)) throw Error();
		const op = relay ? "relay" : operations.get(control.operation);
		if (!op) throw Error();
		body = {owner,disk,instance,bind,op,...(relay ?? {lease:control.lease,stream:control.stream})};
	} catch {
		return new Response(null,{status:400});
	}
	const reply = await volumes("peer",body);
	if (!reply.ok) return reply;
	const opened = body.op === "open" ? await reply.json() : null;
	return new Response(encodeResponse(opened), {headers:{"content-type":"application/protobuf","cache-control":"no-store"}});
}
