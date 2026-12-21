// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { randomBytes } from "node:crypto";

export const CHUNK = 256 * 1024;
const WINDOW = 4;
const MAX_WRITE = 1024 * 1024;
const operations = ["", "read", "write", "flush"];
const validToken = (value) => /^[a-f0-9]{64}$/.test(value ?? "");
const overlayIP = (value) =>
	/^100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.(?:0|[1-9]\d{0,2})\.(?:0|[1-9]\d{0,2})$/.test(value) &&
	value.split(".").every((part) => Number(part) <= 255);

const exec = promisify(execFile);
async function onTailnet(ip, selfOnly) {
	if (!overlayIP(ip)) return false;
	const candidates =
		process.platform === "darwin"
			? ["tailscale", "/Applications/Tailscale.app/Contents/MacOS/Tailscale"]
			: ["tailscale"];
	for (const executable of candidates) {
		try {
			const { stdout } = await exec(executable, ["status", "--json"], {
				timeout: 2000,
				maxBuffer: 4 * 1024 * 1024,
			});
			const status = JSON.parse(stdout);
			if (!status.TUN || status.BackendState !== "Running") return false;
			if (status.Self?.TailscaleIPs?.includes(ip)) return true;
			return !selfOnly && Object.values(status.Peer ?? {}).some((peer) => peer.TailscaleIPs?.includes(ip));
		} catch (error) {
			if (error.code !== "ENOENT") return false;
		}
	}
	return false;
}

function frame(op, offset, length, data) {
	const header = Buffer.alloc(13);
	header[0] = operations.indexOf(op);
	header.writeBigUInt64BE(BigInt(offset), 1);
	header.writeUInt32BE(length, 9);
	return data ? Buffer.concat([header, data]) : header;
}

function connect(url, headers, timeout) {
	return new Promise((resolve, reject) => {
		const ws = new WebSocket(url, { headers, redirect: "error" });
		ws.binaryType = "arraybuffer";
		const timer = setTimeout(() => {
			ws.close();
			reject(Error("disk stream timed out"));
		}, timeout);
		ws.onopen = () => {
			clearTimeout(timer);
			resolve(ws);
		};
		ws.onclose = ws.onerror = () => {
			clearTimeout(timer);
			reject(Error("disk stream unavailable"));
		};
	});
}

// One stream can claim a lease. Reconnection after a partially acknowledged
// write is deliberately impossible. Only the control plane can renew its grant.
export function serveLease(peer, size) {
	let listener,
		claimed = false,
		connecting = false,
		used = false,
		failed = false,
		socket,
		issuing = Promise.resolve(),
		replies = Promise.resolve(),
		count = 0;
	let expires = Date.now() + 45000;
	const timer = setInterval(() => {
		if (Date.now() >= expires) close();
	}, 1000);
	timer.unref();
	function close() {
		clearInterval(timer);
		claimed = true;
		const previous = socket;
		socket = undefined;
		previous?.close();
		listener?.stop(true);
	}
	function claim(ws) {
		if (claimed || Date.now() >= expires) {
			ws.close();
			return false;
		}
		claimed = true;
		socket = ws;
		return true;
	}
	function receive(ws, bytes) {
		if (socket !== ws) return;
		used = true;
		const packet = Buffer.from(bytes);
		if (packet.length < 13 || ++count > WINDOW || Date.now() >= expires) return close();
		const op = operations[packet[0]],
			offset = Number(packet.readBigUInt64BE(1)),
			length = packet.readUInt32BE(9);
		if (
			!op ||
			!Number.isSafeInteger(offset) ||
			length > (op === "write" ? MAX_WRITE : CHUNK) ||
			offset > size - length ||
			packet.length !== 13 + (op === "write" ? length : 0) ||
			(op === "flush" && (offset || length))
		)
			return close();
		// The native connection consumes frames in order. Permit independent
		// reads on the wire together; mutations wait for all preceding replies.
		const barrier = op === "read" ? issuing : replies;
		const result = barrier.then(() => {
			if (failed || socket !== ws || Date.now() >= expires) throw Error("disk stream closed");
			return peer.binary(op, offset, length, op === "write" ? packet.subarray(13) : null);
		});
		if (op !== "read") issuing = result;
		replies = Promise.all([replies, result])
			.then(([, data]) => {
				const response = data ? Buffer.concat([Buffer.from([0]), data]) : Buffer.from([0]);
				if (Date.now() >= expires || ws.send(response) === 0) throw Error("disk stream closed");
				count--;
			})
			.catch(() => {
				failed = true;
				close();
			});
	}
	return {
		renew() {
			if (Date.now() >= expires || (claimed && !socket)) return false;
			expires = Date.now() + 45000;
			return true;
		},
		async direct(ip) {
			if (!(await onTailnet(ip, true))) return null;
			const ticket = randomBytes(32).toString("hex");
			try {
				listener = Bun.serve({
					hostname: ip,
					port: 0,
					idleTimeout: 0,
					fetch(req, server) {
						if (
							claimed ||
							connecting ||
							req.headers.get("authorization") !== "Bearer " + ticket ||
							!server.upgrade(req)
						)
							return new Response(null, { status: 403 });
					},
					websocket: {
						idleTimeout: 0,
						perMessageDeflate: false,
						maxPayloadLength: MAX_WRITE + 13,
						open: claim,
						message: receive,
						close(ws) {
							if (socket === ws) socket = undefined;
						},
					},
				});
				return { port: listener.port, ticket };
			} catch {
				return null;
			}
		},
		async relay(url, ticket) {
			if (
				used ||
				failed ||
				connecting ||
				Date.now() >= expires ||
				!url.startsWith("wss://") ||
				!validToken(ticket)
			)
				throw Error("invalid relay");
			// A direct handshake may reach the provider just as the consumer's
			// connect timeout expires. Switching is safe only before any I/O.
			connecting = true;
			listener?.stop(true);
			socket?.close();
			socket = undefined;
			claimed = false;
			let ws;
			try {
				ws = await connect(url, { Authorization: "Bearer " + ticket }, 8000);
			} finally {
				connecting = false;
			}
			if (!claim(ws)) throw Error("disk already connected");
			ws.onmessage = (e) => receive(ws, e.data);
			ws.onclose = () => {
				if (socket === ws) socket = undefined;
			};
			ws.onerror = close;
		},
		async finish() {
			close();
			await replies;
			if (failed) throw Error("writer requires recovery");
		},
		close,
	};
}

export async function openStream(remote, opened, peerCall) {
	if (opened.stream !== 1) return null;
	let ws,
		transport = "direct";
	const d = opened.direct;
	if (
		process.env.UNKERNEL_DISK_DIRECT !== "0" &&
		d &&
		(await onTailnet(d.host, false)) &&
		Number.isInteger(d.port) &&
		d.port > 0 &&
		d.port <= 65535 &&
		validToken(d.ticket)
	) {
		try {
			ws = await connect(
				"ws://" + d.host + ":" + d.port + "/",
				{ Authorization: "Bearer " + d.ticket },
				1800,
			);
		} catch {
			/* Try the relay before issuing disk I/O. */
		}
	}
	if (!ws) {
		transport = "relay";
		const relay = new URL(remote.url);
		relay.protocol = "wss:";
		relay.pathname += "/stream";
		ws = await connect(
			relay.href,
			{ Authorization: "Bearer " + remote.token, "X-Volume-Lease": opened.lease },
			15000,
		);
	}
	const waiting = [];
	let closed = false;
	function close() {
		if (closed) return;
		closed = true;
		clearInterval(timer);
		ws.close();
		for (const entry of waiting.splice(0)) {
			clearTimeout(entry.deadline);
			entry.reject(Error("disk stream closed"));
		}
	}
	// Short control-plane interruptions must not tear down a healthy data
	// stream. The provider still enforces its 45-second lease independently.
	let expires = Date.now() + 45000;
	let renewing = false;
	const timer = setInterval(async () => {
		if (closed) return;
		if (Date.now() >= expires) {
			console.warn("Disk lease renewal deadline expired", transport);
			close();
			return;
		}
		if (renewing) return;
		renewing = true;
		const sentAt = Date.now();
		try {
			await peerCall(remote, { op: "renew", lease: opened.lease });
			expires = sentAt + 45000;
		} catch (error) {
			console.warn("Disk lease renewal failed", transport, error.status ?? error.name);
			if ([400, 401, 403, 404, 409, 410].includes(error.status)) close();
		} finally { renewing = false; }
	}, 8000);
	timer.unref();
	ws.onclose = ws.onerror = close;
	ws.onmessage = (e) => {
		const entry = waiting.shift();
		if (!entry) return close();
		clearTimeout(entry.deadline);
		if (e.data.byteLength !== entry.length + 1 || new Uint8Array(e.data)[0] !== 0) {
			entry.reject(Error("invalid disk reply"));
			close();
			return;
		}
		entry.resolve(Buffer.from(e.data).subarray(1));
	};
	function request(op, offset, length, data) {
		if (closed || waiting.length >= WINDOW) return Promise.reject(Error("disk stream unavailable"));
		return new Promise((resolve, reject) => {
			waiting.push({
				resolve,
				reject,
				length: op === "read" ? length : 0,
				deadline: setTimeout(close, 30000),
			});
			try {
				ws.send(frame(op, offset, length, data));
			} catch {
				close();
			}
		});
	}
	return { request, close, transport };
}
