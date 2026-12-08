// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { connect } from "cloudflare:sockets";
import { NetStack } from "../core/net.ts";
import { TailscaleClient } from "../core/tailscale/client.ts";
import { newControlState } from "../core/tailscale/control.ts";
import { newTunnelStats } from "../core/net-tunnel.ts";
import { execSubprocess } from "../core/tty.ts";

const internet = {
	connect({ host, port }, events) {
		const socket = connect({ hostname: host, port }, { allowHalfOpen: true });
		const writer = socket.writable.getWriter();
		let closed = false, buffered = 0, paused, resume;
		function finish(error) {
			if (closed) return;
			closed = true;
			resume?.();
			events.onClose(error);
		}
		socket.closed.catch(finish);
		(async () => {
			await socket.opened;
			if (closed) return;
			events.onConnect();
			const reader = socket.readable.getReader();
			try {
				while (!closed) {
					if (paused) await paused;
					const { value, done } = await reader.read();
					if (done) break;
					if (!closed) events.onData(value);
				}
				if (!closed) events.onEnd();
			} finally { reader.releaseLock(); }
		})().catch(finish);
		return {
			write(data) {
				buffered += data.length;
				writer.write(data.slice()).then(() => {
					buffered -= data.length;
					if (!closed) events.onDrain();
				}, finish);
			},
			end() { writer.close().catch(finish); },
			destroy() { closed = true; resume?.(); socket.close().catch(() => {}); },
			pause() { paused ??= new Promise(r => { resume = r; }); },
			resume() { paused = undefined; resume?.(); },
			get buffered() { return buffered; }
		};
	},
	async lookup(name) {
		const url = new URL("https://cloudflare-dns.com/dns-query");
		url.search = new URLSearchParams({ name, type: "A" });
		const response = await fetch(url, { headers: { accept: "application/dns-json" } });
		if (!response.ok) throw new Error("DNS resolver unavailable");
		const answer = await response.json();
		if (answer.Status !== 0) throw Object.assign(new Error("DNS lookup failed"), { code: answer.Status === 3 ? "ENOTFOUND" : "EIO" });
		return (answer.Answer ?? []).filter(rr => rr.type === 1).map(rr => rr.data);
	}
};

// Control and DERP use fetch upgrades in workerd. Private-network access is
// limited to the exact control origin returned by the trusted enrollment helper.
function tunnelSocket(fetchWire) {
	return class {
		readyState = 0;
		bufferedAmount = 0;
		constructor(address, protocols) {
			const url = new URL(address);
			url.protocol = url.protocol === "wss:" ? "https:" : "http:";
			void fetchWire(url, { headers: { Upgrade: "websocket", "Sec-WebSocket-Protocol": protocols.join(", ") }, redirect: "manual" }).then(res => {
				const socket = res.webSocket;
				if (!socket) throw new Error("upgrade refused");
				socket.binaryType = "arraybuffer";
				socket.accept();
				if (this.readyState === 3) { socket.close(); return; }
				this.socket = socket;
				for (const event of ["message","error","close"])
					socket.addEventListener(event, e => { if (event === "close") this.readyState = 3; this["on" + event]?.(e); });
				this.readyState = 1;
				this.onopen?.({});
			}).catch(error => { this.readyState = 3; this.onerror?.(error); this.onclose?.({ code: 1006 }); });
		}
		send(bytes) { this.socket.send(bytes); }
		close(code, reason) { this.readyState = 3; this.socket?.close(code, reason); }
	};
}

export async function guestNetwork(box, spec) {
	let tunnel;
	if (box.env.MANAGED === "1") {
		// Enrollment verifies that this exact instance is running. Delay the
		// exchange until after boot and apply the tunnel to the existing stack.
		const ac = new AbortController();
		box.enrollment = ac;
		const attach = async () => {
			for (let delay = 250; !ac.signal.aborted; delay = Math.min(30000, delay * 2)) {
				await new Promise(resolve => setTimeout(resolve, delay));
				if (ac.signal.aborted) return;
				try {
					const response = await box.env.ENROLL.fetch("http://enroll/" + spec.owner + "/" + spec.instance);
					if (!response.ok) continue;
					const keys = await response.json();
					if (ac.signal.aborted) return;
					const fetchWire = (url, opts) => new URL(url).origin === new URL(keys.server).origin
						? box.env.CONTROL.fetch(url, { ...opts, redirect: "manual" }) : fetch(url, opts);
					tunnel = new TailscaleClient({ controlURL: keys.server, hostname: keys.hostname, authKey: keys.authKey,
						state: { ...newControlState(), machineKey: keys.machineKey, nodeKey: keys.nodeKey },
						fetch: fetchWire, WebSocket: tunnelSocket(fetchWire) });
					stack.tunnel = tunnel;
					stack.stats.tunnel = newTunnelStats();
					tunnel.onPacket = packet => stack.tunnelInput(packet);
					box.tunnel = tunnel;
					tunnel.start();
					if (box.system === "linux") tunnel.attachGuest((script, signal) => execSubprocess(box.host, "sh", ["-c", script], { signal, user: "root" }));
					return;
				} catch { if (!ac.signal.aborted) console.error("sandbox tailnet enrollment unavailable"); }
			}
		};
		box.ctx.waitUntil(attach());
	}
	const stack = new NetStack({ backend: internet });
	return stack;
}
