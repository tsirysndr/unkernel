// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The tab worker's tunnel and API against a fake gateway (a fake WebSocket) and a fake kernel handle (bun run test).
import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.__KW_TRY_ORIGIN__ = "";
globalThis.location = { origin: "https://ssh.example.com" };

// ---- a fake WebSocket the Tunnel connects to ----
class FakeWS {
	static last = null;
	static OPEN = 1;
	constructor(url) { this.url = url; this.sent = []; this.readyState = 0; this.bufferedAmount = 0; FakeWS.last = this; }
	send(d) { this.sent.push(d); }
	close(code, reason) { this.readyState = 3; this.closedWith = { code, reason }; }
	// the gateway's side
	open() { this.readyState = 1; this.onopen?.(); }
	control(obj) { this.onmessage?.({ data: JSON.stringify(obj) }); }
	payload(id, bytes) {
		const f = new Uint8Array(4 + bytes.length);
		new DataView(f.buffer).setUint32(0, id);
		f.set(bytes, 4);
		this.onmessage?.({ data: f.buffer });
	}
	/** Frames sent so far, decoded: control objects and { id, bytes }. */
	frames() {
		return this.sent.map((d) => {
			if (typeof d === "string") return JSON.parse(d);
			const u = new Uint8Array(d);
			return { id: new DataView(u.buffer, u.byteOffset).getUint32(0), bytes: u.subarray(4) };
		});
	}
	take() { const f = this.frames(); this.sent = []; return f; }
}
globalThis.WebSocket = FakeWS;

const enc = new TextEncoder(), dec = new TextDecoder();
const tick = (ms = 0) => new Promise((r) => setTimeout(r, ms));
const text = (frames, id) => dec.decode(concat(frames.filter((f) => f.id === id && f.bytes).map((f) => f.bytes)));
function concat(list) { const out = new Uint8Array(list.reduce((n, b) => n + b.length, 0)); let o = 0; for (const b of list) { out.set(b, o); o += b.length; } return out; }

// ---- a fake kernel handle ----
function fakePty(opts) {
	let push, close;
	const output = new ReadableStream({ start(c) { push = (b) => c.enqueue(b); close = () => c.close(); } });
	const writes = [];
	return { opts, writes, resizes: [], output, pid: 7, pts: 1, cols: opts.cols, rows: opts.rows,
		write: async (d) => { writes.push(d); }, resize(c, r) { this.resizes.push([c, r]); }, async close() { this.closed = true; },
		ended: Promise.resolve({ type: "exit", code: 0 }), emit: (s) => push(enc.encode(s)), end: () => close() };
}
function fakeSub(file, args) {
	let out, err;
	const stdout = new ReadableStream({ start(c) { out = c; } });
	const stderr = new ReadableStream({ start(c) { err = c; } });
	const stdinChunks = [];
	let endRes;
	const ended = new Promise((r) => { endRes = r; });
	return { file, args, stdinChunks, stdout, stderr, ended,
		stdin: new WritableStream({ write(c) { stdinChunks.push(c); }, close() { stdinChunks.push("EOF"); } }),
		close: async () => {},
		finish(code) { out.close(); err.close(); endRes({ type: "exit", code }); },
		out: (s) => out.enqueue(enc.encode(s)), err: (s) => err.enqueue(enc.encode(s)) };
}
function fakeVm() {
	const listeners = new Set();
	const vm = {
		spawned: [], connects: [], execs: [],
		onOutput(l) { listeners.add(l); return () => listeners.delete(l); },
		emitConsole(s) { for (const l of listeners) l(enc.encode(s)); },
		exited: new Promise(() => {}),
		stats: () => ({ jit: { enabled: true } }),
		tailscale: { status: () => ({ name: "amber-otter-42.ts.example.", addresses: ["100.64.0.9", "fd7a::1"] }) },
		async exec(file, args, opts) { vm.execs.push({ file, args, opts }); return { stdout: "\nUKMON_READY\nUKMON_BEGIN\nSYS\tLinux 7.3\thost\nCPU 1 2 3 4 5\nUKMON_END\n", stderr: "", exitCode: 0, signal: null }; },
		async spawn(file, args, opts) {
			const s = opts?.pty === false ? fakeSub(file, args) : fakePty(opts);
			vm.spawned.push(s);
			return s;
		},
		async connect(port, opts) {
			if (port === 9) { const e = new Error("kwtty: connect: ECONNREFUSED"); e.code = "ECONNREFUSED"; throw e; }
			let push, close;
			const readable = new ReadableStream({ start(c) { push = (b) => c.enqueue(b); close = () => c.close(); } });
			const written = [];
			const c = { port, readable, written, writable: new WritableStream({ write(b) { written.push(b); }, close() { written.push("EOF"); } }), close: async () => {}, emit: (s) => push(enc.encode(s)), end: () => close() };
			vm.connects.push(c);
			return c;
		},
	};
	return vm;
}

const { Tunnel } = await import("../src/gateway/tunnel.ts");
const { Machine } = await import("../src/gateway/machine.ts");
const { handleRequest } = await import("../src/gateway/api.ts");
const { handleOpen } = await import("../src/gateway/sockets.ts");

const OWNER = "a".repeat(64), INSTANCE = "b".repeat(64), TOKEN = "t".repeat(64);
const LINK = "9".repeat(32);
const reg = { link: LINK, slot: `tab-${"c".repeat(32)}`, name: "amber-otter-42", owner: OWNER, ticket: "x", token: TOKEN, instance: INSTANCE, ssh: "ssh amber-otter-42@ssh.example.com", tunnel: "wss://ssh.example.com/t", tailnet: { server: "https://ssh.example.com", controlPublicKey: "mkey:" + "0".repeat(64) } };
const AUTH = { authorization: `Bearer ${TOKEN}` };

function setup({ attach = true } = {}) {
	const box = new Machine(Machine.infoFrom(reg, { cpus: 2, memoryMiB: 1024, diskBytes: 4 * 2 ** 30 }));
	const vm = fakeVm();
	if (attach) box.attach(vm);
	const states = [];
	const t = new Tunnel(reg.tunnel, { request: (r) => handleRequest(box, r), open: (s) => handleOpen(box, s) }, { onState: (s, d) => states.push([s, d.refused]) });
	t.start();
	const ws = FakeWS.last;
	ws.open();
	return { box, vm, t, ws, states };
}

async function request(ws, id, method, path, { headers = {}, body } = {}) {
	ws.control({ type: "request", id, method, path, headers });
	if (body) ws.payload(id, enc.encode(body));
	ws.control({ type: "end", id });
	for (let i = 0; i < 300 && !ws.frames().some((f) => f.type === "end" && f.id === id); i++) await tick(5);
	const frames = ws.take();
	const res = frames.find((f) => f.type === "response" && f.id === id);
	return { res, body: text(frames, id), frames };
}

test("ping is answered with pong; the state goes online", async () => {
	const { ws, states, t } = setup();
	ws.control({ type: "ping" });
	assert.deepEqual(ws.take(), [{ type: "pong" }]);
	assert.deepEqual(states, [["connecting", false], ["online", false]]);
	t.stop();
});

test("the bearer token is checked on every request", async () => {
	const { ws, t } = setup();
	let r = await request(ws, 1, "GET", "/v1/ssh-node");
	assert.equal(r.res.status, 401);
	r = await request(ws, 3, "GET", "/v1/ssh-node", { headers: { Authorization: "Bearer nope" } });
	assert.equal(r.res.status, 401);
	r = await request(ws, 5, "GET", "/v1/ssh-node", { headers: AUTH });
	assert.equal(r.res.status, 200);
	assert.deepEqual(JSON.parse(r.body), { id: "c".repeat(32), keys: [OWNER], relocation: 0 });
	t.stop();
});

test("node, resources, claim and status", async () => {
	const { ws, t } = setup();
	let r = await request(ws, 1, "GET", "/v1/ssh-node/resources", { headers: AUTH });
	assert.deepEqual(JSON.parse(r.body), { cpus: 2, cpu_overcommit: false, memory_bytes: 1024 * 1048576, disk_bytes: 4 * 2 ** 30 });
	r = await request(ws, 3, "PUT", `/v1/ssh-machines/${OWNER}`, { headers: { ...AUTH, "content-type": "application/json" }, body: JSON.stringify({ guest: "debian", cpus: 2, memory_mib: 1024, daily_seconds: 3600, network: true }) });
	assert.equal(r.res.status, 200);
	assert.deepEqual(JSON.parse(r.body), { id: INSTANCE });
	r = await request(ws, 5, "PUT", `/v1/ssh-machines/${OWNER}`, { headers: AUTH });
	assert.equal(r.res.status, 400);
	r = await request(ws, 7, "GET", `/v1/ssh-machines/${OWNER}`, { headers: AUTH });
	const st = JSON.parse(r.body);
	assert.equal(st.state, "running");
	assert.equal(st.id, INSTANCE);
	assert.equal(st.name, "amber-otter-42");
	assert.deepEqual(st.network, { hostname: "amber-otter-42.ts.example", ip: "100.64.0.9" });
	assert.equal(st.can_share, false);
	r = await request(ws, 9, "GET", `/v1/machines/${INSTANCE}`, { headers: AUTH });
	assert.equal(JSON.parse(r.body).cpus, 2);
	r = await request(ws, 11, "GET", `/v1/ssh-machines/${"d".repeat(64)}`, { headers: AUTH });
	assert.equal(r.res.status, 404);
	r = await request(ws, 13, "POST", `/v1/machines/${INSTANCE}/stop`, { headers: AUTH });
	assert.equal(r.res.status, 204);
	r = await request(ws, 15, "POST", `/v1/machines/${INSTANCE}/start`, { headers: AUTH });
	assert.deepEqual(JSON.parse(r.body), { started: true });
	r = await request(ws, 17, "POST", `/v1/machines/${INSTANCE}/herder`, { headers: AUTH });
	assert.equal(r.res.status, 501);
	r = await request(ws, 19, "GET", `/v1/ssh-node`, { headers: { ...AUTH, "x-unkernel-node": "zz" } });
	assert.equal(r.res.status, 409);
	t.stop();
});

test("logs: the buffer, run and offset, follow", async () => {
	const { ws, vm, box, t } = setup();
	vm.emitConsole("hello ");
	vm.emitConsole("world\n");
	let r = await request(ws, 1, "GET", `/v1/machines/${INSTANCE}/logs`, { headers: AUTH });
	assert.equal(r.body, "hello world\n");
	assert.equal(r.res.headers["x-log-run"], String(box.run));
	assert.equal(r.res.headers["x-log-offset"], "0");
	const t0 = Date.now();
	r = await request(ws, 3, "GET", `/v1/machines/${INSTANCE}/logs?run=${box.run}&offset=12&follow`, { headers: AUTH });
	assert.equal(r.body, "");
	assert.ok(Date.now() - t0 >= 450, "follow waits");
	assert.equal(r.res.headers["x-log-offset"], "12");
	vm.emitConsole("more");
	r = await request(ws, 5, "GET", `/v1/machines/${INSTANCE}/logs?run=${box.run}&offset=12`, { headers: AUTH });
	assert.equal(r.body, "more");
	r = await request(ws, 7, "GET", `/v1/machines/${INSTANCE}/logs?run=0&offset=12`, { headers: AUTH });
	assert.equal(r.body, "hello world\nmore", "another run: everything");
	t.stop();
});

test("the monitor event stream samples with monitor.sh and stops on abort", async () => {
	const { ws, vm, t } = setup();
	ws.control({ type: "request", id: 1, method: "GET", path: `/v1/events?monitor=${INSTANCE}`, headers: AUTH });
	ws.control({ type: "end", id: 1 });
	for (let i = 0; i < 100 && !ws.frames().some((f) => f.bytes && dec.decode(f.bytes).includes("event: monitor")); i++) await tick(5);
	const frames = ws.take();
	const res = frames.find((f) => f.type === "response");
	assert.equal(res.headers["content-type"], "text/event-stream");
	const body = text(frames, 1);
	assert.ok(body.startsWith(": connected\n\n"));
	const data = JSON.parse(/event: monitor\ndata: (.*)\n\n/.exec(body)[1]);
	assert.deepEqual(data.lines, ["SYS\tLinux 7.3\thost", "CPU 1 2 3 4 5"]);
	assert.equal(vm.execs[0].file, "/bin/sh");
	assert.ok(vm.execs[0].args[1].includes("UKMON_BEGIN"));
	assert.equal(vm.execs[0].opts.input, "sample\n");
	assert.ok(!frames.some((f) => f.type === "end"), "the stream goes on");
	ws.control({ type: "abort", id: 1 });
	await tick(20);
	assert.ok(!ws.frames().some((f) => f.type === "end"), "no end after an abort");
	t.stop();
});

test("terminals: a login shell on a pty, resize, output, close", async () => {
	const { ws, vm, t } = setup();
	ws.control({ type: "open", id: 2, path: `/v1/machines/${INSTANCE}/terminals?rows=30&cols=100`, headers: AUTH });
	assert.deepEqual(ws.take(), [{ type: "opened", id: 2 }]);
	await tick(10);
	const pty = vm.spawned[0];
	assert.equal(pty.opts.cols, 100);
	assert.equal(pty.opts.rows, 30);
	ws.payload(2, enc.encode("ls\r"));
	ws.control({ type: "text", id: 2, data: JSON.stringify({ cols: 120, rows: 40 }) });
	await tick(10);
	assert.deepEqual(pty.writes.map((w) => dec.decode(w)), ["ls\r"]);
	assert.deepEqual(pty.resizes, [[120, 40]]);
	pty.emit("$ ls\r\n");
	await tick(10);
	const out = ws.take();
	assert.equal(text(out, 2), "$ ls\r\n");
	pty.end();
	await tick(20);
	assert.deepEqual(ws.take(), [{ type: "close", id: 2, code: 1000, reason: "" }]);
	t.stop();
});

test("terminals wait for the kernel", async () => {
	const { ws, vm, box, t } = setup({ attach: false });
	ws.control({ type: "open", id: 4, path: `/v1/machines/${INSTANCE}/terminals`, headers: AUTH });
	assert.deepEqual(ws.take(), [{ type: "opened", id: 4 }]);
	await tick(20);
	assert.equal(vm.spawned.length, 0);
	box.attach(vm);
	await tick(10);
	assert.equal(vm.spawned.length, 1);
	assert.equal(vm.spawned[0].opts.cols, 80);
	ws.control({ type: "close", id: 4, code: 1001, reason: "" });
	await tick(5);
	assert.equal(vm.spawned[0].closed, true);
	t.stop();
});

test("tcp: ready, bytes both ways, eof both ways; a closed port is told", async () => {
	const { ws, vm, t } = setup();
	ws.control({ type: "open", id: 6, path: `/v1/machines/${INSTANCE}/tcp/8080`, headers: AUTH });
	await tick(10);
	assert.deepEqual(ws.take(), [{ type: "opened", id: 6 }, { type: "text", id: 6, data: "ready" }]);
	ws.payload(6, enc.encode("GET / HTTP/1.0\r\n\r\n"));
	ws.control({ type: "text", id: 6, data: "eof" });
	await tick(10);
	const c = vm.connects[0];
	assert.equal(dec.decode(c.written[0]), "GET / HTTP/1.0\r\n\r\n");
	assert.equal(c.written[1], "EOF");
	c.emit("HTTP/1.0 200 OK\r\n");
	c.end();
	await tick(10);
	const f = ws.take();
	assert.equal(text(f, 6), "HTTP/1.0 200 OK\r\n");
	assert.deepEqual(f.at(-1), { type: "text", id: 6, data: "eof" });
	ws.control({ type: "open", id: 8, path: `/v1/machines/${INSTANCE}/tcp/9`, headers: AUTH });
	await tick(10);
	const g = ws.take();
	assert.equal(g[0].type, "opened");
	assert.match(g[1].data, /ECONNREFUSED/);
	assert.deepEqual(g[2], { type: "close", id: 8, code: 1011, reason: "guest connection unavailable" });
	ws.control({ type: "open", id: 10, path: `/v1/machines/${INSTANCE}/tcp/70000`, headers: AUTH });
	const h = ws.take();
	assert.equal(h[0].status, 400);
	assert.equal(h.at(-1).type, "end");
	t.stop();
});

test("rex: ready, stdout, stderr, exit", async () => {
	const { ws, vm, t } = setup();
	ws.control({ type: "open", id: 12, path: `/v1/machines/${INSTANCE}/rex/dial`, headers: AUTH });
	await tick(10);
	assert.deepEqual(ws.take(), [{ type: "opened", id: 12 }, { type: "text", id: 12, data: "ready" }]);
	const p = vm.spawned[0];
	assert.equal(p.file, "/usr/local/bin/rex");
	assert.deepEqual(p.args, ["--timeout", "120s", "__internal", "dial-stdio"]);
	ws.payload(12, enc.encode("hi"));
	ws.control({ type: "text", id: 12, data: "eof" });
	await tick(10);
	assert.deepEqual(p.stdinChunks.map((c) => (c === "EOF" ? c : dec.decode(c))), ["hi", "EOF"]);
	p.out("data");
	p.err("warn");
	p.finish(0);
	await tick(20);
	const f = ws.take();
	assert.equal(text(f, 12), "data");
	assert.ok(f.some((x) => x.type === "text" && x.data === "stderr:warn"));
	assert.ok(f.some((x) => x.type === "text" && x.data === "exit:0"));
	assert.deepEqual(f.at(-1), { type: "close", id: 12, code: 1000, reason: "" });
	t.stop();
});

test("herdr: frames prefixed with the stream, exit", async () => {
	const { ws, vm, t } = setup();
	ws.control({ type: "open", id: 14, path: `/v1/machines/${INSTANCE}/herdr?op=version`, headers: AUTH });
	await tick(20);
	assert.deepEqual(ws.take(), [{ type: "opened", id: 14 }]);
	assert.equal(vm.execs[0].args[2], "herdr-locate", "herdr-core is looked for first");
	const p = vm.spawned[0];
	assert.deepEqual(p.args, ["--version"]);
	p.out("1.0");
	p.err("e");
	p.finish(3);
	await tick(20);
	const f = ws.take();
	assert.deepEqual(Array.from(f[0].bytes), [0, ...enc.encode("1.0")]);
	assert.deepEqual(Array.from(f[1].bytes), [1, ...enc.encode("e")]);
	assert.deepEqual(f[2], { type: "text", id: 14, data: "exit:3" });
	ws.control({ type: "open", id: 16, path: `/v1/machines/${INSTANCE}/herdr?op=bogus`, headers: AUTH });
	assert.equal(ws.take()[0].status, 400);
	t.stop();
});

test("opens are refused without the token or on an unknown path", async () => {
	const { ws, t } = setup();
	ws.control({ type: "open", id: 18, path: `/v1/machines/${INSTANCE}/terminals` });
	let f = ws.take();
	assert.equal(f[0].status, 401);
	assert.equal(f.at(-1).type, "end");
	ws.control({ type: "open", id: 20, path: `/v1/machines/${INSTANCE}/files`, headers: AUTH });
	f = ws.take();
	assert.equal(f[0].status, 404);
	t.stop();
});

test("a closed socket before opening counts as refused; a drop reconnects with backoff", async () => {
	const states = [];
	const t = new Tunnel("wss://x/t", { request: async () => ({ status: 200 }), open: () => null }, { onState: (s, d) => states.push([s, d.refused]) });
	t.start();
	FakeWS.last.onclose?.({ code: 1006, reason: "" });
	assert.deepEqual(states, [["connecting", false], ["offline", true]]);
	await tick(1050);
	assert.equal(states.at(-1)[0], "connecting", "reconnected after 1 s");
	FakeWS.last.open();
	assert.equal(states.at(-1)[0], "online");
	FakeWS.last.onclose?.({ code: 1006, reason: "" });
	assert.deepEqual(states.at(-1), ["offline", false]);
	t.stop();
});

const { installPrompt, PROMPT_FILE, PROMPT_SH } = await import("../src/sandbox/prompt.ts");
test("the sandbox prompt is written as root before the first terminal", async () => {
	const box = new Machine(Machine.infoFrom(reg, { cpus: 1, memoryMiB: 512, diskBytes: 0 }));
	const vm = fakeVm();
	let release;
	const slow = new Promise((r) => { release = r; });
	vm.exec = async (file, args, opts) => { vm.execs.push({ file, args, opts }); await slow; return { stdout: "", stderr: "", exitCode: 0, signal: null }; };
	const logs = [];
	box.attach(vm, installPrompt(vm, (m) => logs.push(m)));
	const t = new Tunnel(reg.tunnel, { request: (r) => handleRequest(box, r), open: (s) => handleOpen(box, s) }, {});
	t.start();
	const ws = FakeWS.last;
	ws.open();
	ws.control({ type: "open", id: 2, path: `/v1/machines/${INSTANCE}/terminals`, headers: AUTH });
	await tick(20);
	assert.equal(vm.execs.length, 1);
	assert.equal(vm.execs[0].opts.user, "root");
	assert.equal(vm.execs[0].opts.input, PROMPT_SH);
	assert.equal(vm.execs[0].args[3], PROMPT_FILE);
	assert.ok(PROMPT_SH.startsWith("PS1='\\[\\e[38;2;123;110;248m\\]\\u@sandbox\\[\\e[0m\\]:\\w\\$ '\n"));
	assert.match(PROMPT_SH, /ATUIN_DAEMON__AUTOSTART/);
	assert.equal(vm.spawned.length, 0, "no shell before the prompt is in place");
	release();
	await tick(20);
	assert.equal(vm.spawned.length, 1);
	assert.equal(vm.spawned[0].opts.user, undefined, "the default user's login shell");
	assert.match(logs[0], /written/);
	t.stop();
});

const { register, validRegistration, discoKeyFor, saveDiscoKey, DISCO_KEY, GatewayError, SandboxBusy } = await import("../src/gateway/registration.ts");
test("registration: the link is required, restore is sent as the body, 409 is a GatewayError", async () => {
	assert.equal(validRegistration(reg), true);
	assert.equal(validRegistration({ ...reg, link: undefined }), false);
	assert.equal(validRegistration({ ...reg, link: "zz" }), false);
	const calls = [];
	let status = 201, body = reg;
	globalThis.fetch = async (url, init) => { calls.push({ url, init }); return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } }); };
	let r = await register();
	assert.equal(r.link, LINK);
	assert.equal(calls[0].url, "https://ssh.example.com/v1/workspaces/try");
	assert.equal(calls[0].init.method, "POST");
	assert.equal(calls[0].init.body, undefined);
	r = await register({ restore: LINK });
	assert.equal(calls[1].init.headers["content-type"], "application/json");
	assert.deepEqual(JSON.parse(calls[1].init.body), { restore: LINK });
	assert.equal(calls[1].init.headers.prefer, "sandbox-status");
	status = 200; body = { state: "busy" };
	await assert.rejects(register({ restore: LINK }), SandboxBusy);
	status = 409; body = { error: "that sandbox is still open" };
	await assert.rejects(register({ restore: LINK }), (e) => e instanceof GatewayError && e.status === 409 && /still open/.test(e.message));
	status = 201; body = { ...reg, link: undefined };
	await assert.rejects(register(), /expected shape/);
});

test("the disco key is kept per link in localStorage, the newest 20", () => {
	const store = new Map();
	globalThis.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v), removeItem: (k) => store.delete(k) };
	assert.equal(discoKeyFor(LINK), null);
	const key = "privkey:" + "a".repeat(64);
	assert.equal(saveDiscoKey(LINK, key), true);
	assert.equal(discoKeyFor(LINK), key);
	for (let i = 0; i < 25; i++) saveDiscoKey(String(i).padStart(32, "0"), "privkey:" + "b".repeat(64));
	const kept = JSON.parse(store.get(DISCO_KEY));
	assert.equal(Object.keys(kept).length, 20);
	assert.equal(discoKeyFor(LINK), null, "the oldest went");
	assert.equal(discoKeyFor("24".padStart(32, "0")), "privkey:" + "b".repeat(64));
});

test("rollback routes waiting gateway terminals to the replacement kernel", async () => {
    const box = new Machine(Machine.infoFrom(reg, { cpus: 1, memoryMiB: 512, diskBytes: 0 }));
    const original = fakeVm();
    const next = fakeVm();
    const preparing = Promise.withResolvers();
    box.attach(original, preparing.promise);
    box.detach();
    const waiting = box.ready();
    preparing.resolve();
    box.attach(next);
    assert.equal(await waiting, next);
    assert.equal(await box.ready(), next);
});
