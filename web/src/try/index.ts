// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Try mode (config.ts `?try=1`): this tab is a "tab worker" of the SSH
// gateway (native/examples/try/PROTOCOL.md). main.tsx calls startTry() as
// soon as the page runs: the tab registers (registration.ts: the saved
// registration of this tab, else a new one), opens the tunnel (tunnel.ts)
// and serves the machine API over it (api.ts, sockets.ts, monitor.ts)
// against the kernel boot.ts then boots and hands over with attachTry();
// terminals the gateway opens before that wait for it. The machine counts
// as running from the moment the tunnel is up. Once it is, the tab enrolls
// on the sandbox tailnet (registration.ts enroll(), retried while the
// gateway does not see the machine yet) and boot.ts gets the node's spec
// from tryTailscaleSpec() (the gateway's keys, not the URL's: config.ts's
// guard does not apply): the login server and its key from the
// registration, the auth key, host name and node keys from the enrollment.
// The node's events go through onTryTailscaleEvent() to the page's
// Tailscale view (tailscale.ts), nothing is saved in localStorage.
// A reconnect uses the tab's existing registration and ticket. The
// address stays visible if that registration expires. The view (try$, useTry()) drives the page's bar
// (TryApp.tsx): the ssh command, the tunnel's state, the tailnet name and
// address; its terminal takes the kernel from `vm`.
import { useSyncExternalStore } from "react";
import type { Config } from "../config.ts";
import { KW } from "../kw.ts";
import { loadTailscale, type KernelHandle, type TailscaleEvent, type TailscaleSpec } from "../sdk.ts";
import { createStore } from "../store.ts";
import { attachTryTailscale, tryTailscaleEvent } from "../tailscale.ts";
import { handleRequest } from "./api.ts";
import { Machine } from "./machine.ts";
import { installPrompt } from "./prompt.ts";
import { enroll, GatewayError, loadSaved, register, saveSaved, type Enrollment, type Registration } from "./registration.ts";
import { handleOpen } from "./sockets.ts";
import { Tunnel } from "./tunnel.ts";

export type TryPhase = "off" | "registering" | "connecting" | "online" | "offline" | "failed" | "expired";
export type TailnetPhase = "waiting" | "enrolling" | "joining" | "running" | "failed" | "off";

export interface TryView {
	phase: TryPhase;
	/** The tab's name (the ssh user), the ssh command and the gateway's host. */
	name: string;
	ssh: string;
	host: string;
	instance: string;
	tailnet: { state: TailnetPhase; hostname: string; ip: string; error?: string };
	/** Why registering or the tunnel failed (the last error). */
	error?: string;
	/** Date.now() when the tunnel went offline, while it is. */
	offlineSince?: number;
	/** The kernel, from the moment boot.ts made it (attachTry(); its console streams while it boots; TryApp.tsx). */
	vm: KernelHandle | null;
}

export const try$ = createStore<TryView>({ phase: "off", name: "", ssh: "", host: "", instance: "", tailnet: { state: "waiting", hostname: "", ip: "" }, vm: null });

/** A field of the try view; the component re-renders when it changes. */
export function useTry<U>(select: (v: TryView) => U): U {
	return useSyncExternalStore(try$.subscribe, () => select(try$.get()));
}

const set = (p: Partial<TryView>) => try$.set(p);
const setTailnet = (p: Partial<TryView["tailnet"]>) => try$.set((v) => ({ tailnet: { ...v.tailnet, ...p } }));
const log = (m: string) => { console.log(m); KW.ui?.hostLog(m); };

// React mounts the terminal before boot.ts starts the kernel. Use the boot
// callback so chunks emitted before the kernel handle is ready still reach it.
let bootOutput: ((bytes: Uint8Array) => void) | undefined;
export function onTryBootOutput(write: (bytes: Uint8Array) => void): () => void {
	bootOutput = write;
	return () => { if (bootOutput === write) bootOutput = undefined; };
}
export function writeTryBootOutput(bytes: Uint8Array): void {
	bootOutput?.(bytes);
}

/** How long to keep trying to enroll before booting without the tailnet. */
const ENROLL_MAX_MS = 150_000;
/** Bound how long boot waits for the gateway before starting with Wisp. */
const BOOT_ENROLL_WAIT_MS = 15_000;
/** After the gateway's grace period, a refused tunnel needs a fresh tab load. */
const GRACE_MS = 60_000;
/** Registering again waits these long, the last repeated. */
const REGISTER_BACKOFF_MS = [2000, 5000, 10000, 20000, 30000];
const PRIVKEY = /^privkey:[0-9a-f]{64}$/i;
const MKEY = /^mkey:[0-9a-f]{64}$/i;

let started = false;
let reg: Registration | null = null;
let box: Machine | null = null;
let tunnel: Tunnel | null = null;
let pendingVm: KernelHandle | null = null;
let machineFacts = { cpus: 1, memoryMiB: 0, diskBytes: 0 };
const online = deferred<void>();
const pageClosed = deferred<void>();
/** The enrollment (null: given up), once; tryTailscaleSpec() waits for it. */
const enrolled = deferred<{ reg: Registration; e: Enrollment } | null>();

function deferred<T>(): { promise: Promise<T>; resolve: (v: T) => void; done: boolean } {
	const d = { done: false } as { promise: Promise<T>; resolve: (v: T) => void; done: boolean };
	d.promise = new Promise<T>((r) => { d.resolve = (v) => { d.done = true; r(v); }; });
	return d;
}

const hostOf = (ssh: string) => ssh.split("@")[1]?.trim() ?? "";
const delay = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** A duplicated tab can inherit sessionStorage, but cannot use the original tab's lock. */
function holdTabSlot(slot: string): Promise<boolean> {
	if (!navigator.locks) {
		const navigation = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined;
		return Promise.resolve(navigation?.type === "reload" || navigation?.type === "back_forward");
	}
	return new Promise((resolve) => {
		void navigator.locks.request(`kwtry:${slot}`, { ifAvailable: true }, (lock) => {
			resolve(!!lock);
			if (lock) return pageClosed.promise;
		}).catch(() => resolve(false));
	});
}

/** main.tsx: register, open the tunnel and serve (once). */
export function startTry(cfg: Config): void {
	if (started) return;
	started = true;
	machineFacts = { cpus: cfg.cpus, memoryMiB: cfg.memMiB, diskBytes: cfg.data ? cfg.dataSizeGiB * 1073741824 : 0 };
	// The tunnel's close starts the gateway's grace period at once; the registration stays for a reload within it.
	addEventListener("pagehide", () => {
		pageClosed.resolve();
		tunnel?.stop(1000, "tab closing");
	});
	void (async () => {
		const saved = loadSaved();
		let r: Registration;
		if (saved && await holdTabSlot(saved.registration.slot)) {
			r = saved.registration;
			log(`[try] this tab's registration: ${r.name} (kept for a reload)`);
		} else {
			saveSaved(null);
			r = await obtainRegistration();
			await holdTabSlot(r.slot);
			if (!pageClosed.done) saveSaved({ registration: r });
		}
		if (pageClosed.done) return;
		serve(r);
		void enrollLoop();
	})();
}

/** A new registration, retried with backoff (the gateway rate-limits per IP). */
async function obtainRegistration(): Promise<Registration> {
	set({ phase: "registering", error: undefined });
	for (let attempt = 0; ; attempt++) {
		try {
			const r = await register();
			log(`[try] registered as ${r.name} (${r.ssh})`);
			return r;
		} catch (e) {
			const backoff = REGISTER_BACKOFF_MS[Math.min(attempt, REGISTER_BACKOFF_MS.length - 1)]!;
			const limited = e instanceof GatewayError && e.status === 429;
			const wait = limited ? Math.max(backoff, e.retryAfterMs ?? 60_000) : backoff;
			const why = limited ? `Too many registrations. Retrying in ${Math.ceil(wait / 1000)} seconds.` : (e as Error)?.message ?? String(e);
			log(limited ? `[try] ${why}` : `[try] registering failed: ${why}; again in ${wait / 1000} s`);
			set({ phase: "failed", error: limited ? why : `Registration failed: ${why}` });
			await delay(wait);
		}
	}
}

/** Serve the machine for registration `r` over its tunnel. */
function serve(r: Registration): void {
	reg = r;
	const info = Machine.infoFrom(r, machineFacts);
	if (box) box.info = info;
	else {
		box = new Machine(info);
		if (pendingVm) box.attach(pendingVm, tryGuestReady(pendingVm));
	}
	set({ phase: "connecting", name: r.name, ssh: r.ssh, host: hostOf(r.ssh), instance: r.instance, error: undefined, offlineSince: undefined });
	const b = box;
	const url = new URL(r.tunnel);
	url.searchParams.set("ticket", r.ticket);
	const t = new Tunnel(url.href, { request: (req) => handleRequest(b, req), open: (sock) => handleOpen(b, sock) }, { log, onState: (s, d) => onTunnel(t, s, d) });
	tunnel = t;
	t.start();
}

function onTunnel(t: Tunnel, state: "connecting" | "online" | "offline", d: { refused: boolean }): void {
	if (t !== tunnel || !reg || pageClosed.done) return;
	if (state === "online") {
		set({ phase: "online", error: undefined, offlineSince: undefined });
		if (!online.done) log(`[try] ssh: ${reg.ssh}`);
		online.resolve();
		log(`[try] tunnel online: ${reg.ssh}`);
		return;
	}
	if (state === "connecting") {
		if (try$.get().phase !== "offline") set({ phase: "connecting" });
		return;
	}
	const since = try$.get().offlineSince ?? Date.now();
	set({ phase: "offline", offlineSince: since, error: d.refused ? "the gateway refused the tunnel" : "the tunnel closed; reconnecting" });
	if (d.refused && Date.now() - since >= GRACE_MS) {
		tunnel = null;
		t.stop(1000, "registration unavailable");
		saveSaved(null);
		set({ phase: "expired", error: "Reload to register a new SSH address" });
	}
}

/** Enroll on the tailnet once this tab's tunnel is up. */
async function enrollLoop(): Promise<void> {
	await online.promise;
	const r = reg!;
	setTailnet({ state: "enrolling", error: undefined });
	try {
		const e = await enroll(r, { deadline: Date.now() + ENROLL_MAX_MS, onRetry: (why, next) => log(`[try] tailnet enrollment: ${why}; again in ${next / 1000} s`) });
		log(`[try] enrolled on the tailnet as ${e.hostname}`);
		enrolled.resolve({ reg: r, e });
	} catch (err) {
		const why = (err as Error)?.message ?? String(err);
		log(`[try] tailnet: not joined: ${why}`);
		setTailnet({ state: "failed", error: why });
		enrolled.resolve(null);
	}
}

/** A fresh "privkey:" (the node's disco key, kept per tab so a reload keeps its paths). */
function newPrivKey(): string {
	return `privkey:${Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

/**
 * boot.ts: the `net.tailscale` spec from the enrollment (null: not enrolled
 * in time, or the client's module did not load; the boot goes on with Wisp
 * only). The login server and its key come from the registration.
 */
export async function tryTailscaleSpec(): Promise<TailscaleSpec | null> {
	const got = await Promise.race([enrolled.promise, delay(BOOT_ENROLL_WAIT_MS).then(() => null)]);
	if (!enrolled.done) log("[try] Starting Linux without waiting longer for tailnet enrollment");
	if (!got) return null;
	try {
		await loadTailscale();
	} catch (e) {
		const why = `the Tailscale module did not load (${(e as Error)?.message ?? e})`;
		log(`[try] tailnet: ${why}`);
		setTailnet({ state: "failed", error: why });
		return null;
	}
	const { reg: r, e } = got;
	const saved = loadSaved();
	const discoKey = saved?.discoKey && PRIVKEY.test(saved.discoKey) ? saved.discoKey : newPrivKey();
	saveSaved({ registration: saved?.registration ?? r, discoKey });
	const server = (r.tailnet.server || e.server).replace(/\/+$/, "");
	const keyed = PRIVKEY.test(e.machineKey) && PRIVKEY.test(e.nodeKey);
	if (!keyed) log("[try] tailnet: the enrollment gave no node keys; the node makes its own");
	setTailnet({ state: "joining" });
	return {
		controlURL: server,
		...(r.tailnet.controlPublicKey && MKEY.test(r.tailnet.controlPublicKey) ? { controlPublicKey: r.tailnet.controlPublicKey } : {}),
		authKey: e.authKey,
		hostname: e.hostname,
		...(keyed ? { state: { machineKey: e.machineKey, nodeKey: e.nodeKey, discoKey, controlURL: server } } : {}),
	};
}

/** boot.ts createKernel's onTailscale in try mode: the page's Tailscale view (nothing saved) and the applet's. */
export function onTryTailscaleEvent(e: TailscaleEvent): void {
	tryTailscaleEvent(e);
	if (e.type !== "status") return;
	const st = e.status;
	const ip = st.addresses.find((a) => !a.includes(":")) ?? st.addresses[0] ?? "";
	switch (st.state) {
		case "running": setTailnet({ state: "running", hostname: st.name.replace(/\.$/, ""), ip: ip.split("/")[0]!, error: undefined }); break;
		case "stopped": case "logged-out": setTailnet({ state: "off", error: st.error }); break;
		default: setTailnet({ state: "joining", ...(st.error ? { error: st.error } : {}) });
	}
}

const prepared = new WeakMap<KernelHandle, Promise<KernelHandle>>();

/**
 * The kernel once the guest is set up for try mode (prompt.ts, once per
 * kernel): what the desktop's terminals (boot.ts) and the gateway's
 * (machine.ts ready()) wait for before they spawn a shell.
 */
export function tryGuestReady(vm: KernelHandle): Promise<KernelHandle> {
	let p = prepared.get(vm);
	if (!p) prepared.set(vm, p = installPrompt(vm, log).then(() => vm));
	return p;
}

/** boot.ts: the kernel runs (the gateway's waiting terminals get their shells once the guest is set up). */
export function attachTry(vm: KernelHandle): void {
	pendingVm = vm;
	set({ vm });
	box?.attach(vm, tryGuestReady(vm));
	const server = reg?.tailnet.server ?? "";
	if (enrolled.done) {
		attachTryTailscale(vm, server);
		if (!vm.tailscale) setTailnet({ state: "failed", error: "the SDK started no Tailscale node" });
	} else {
		// Still enrolling when the kernel came up: the node was not part of this boot.
		void enrolled.promise.then((got) => { if (got && !vm.tailscale) setTailnet({ state: "failed", error: "enrolled after the boot: reboot to join the tailnet" }); });
	}
	void vm.exited.then(() => { if (try$.get().tailnet.state === "running") setTailnet({ state: "off" }); });
}

/** Put `text` on the clipboard (the Clipboard API, secure contexts); false where the page cannot. */
export async function copy(text: string): Promise<boolean> {
	try {
		if (navigator.clipboard?.writeText && isSecureContext) { await navigator.clipboard.writeText(text); return true; }
	} catch {}
	return false;
}
