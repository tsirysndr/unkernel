// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Try mode's identity with the SSH gateway (native/examples/try/PROTOCOL.md,
// Registration and Tailnet): the registration (POST /v1/workspaces/try: the
// tab's slot, its name, the owner key, the tunnel ticket, the bearer token
// the gateway sends back, the machine id, the ssh command and the tunnel
// URL), kept in sessionStorage so a reload keeps the same tab identity
// while the ticket is valid, and the tailnet enrollment (POST
// /v1/sandbox-enroll/{owner}/{instance} with the token), retried with
// backoff while the gateway does not yet see the machine running (403 and
// 5xx). The gateway's origin is a build-time setting (KW_TRY_ORIGIN,
// vite.config.ts; the page's own origin by default), never the URL's: a
// link must not be able to hand the guest to another server.

/** What POST /v1/workspaces/try answers. */
export interface Registration {
	slot: string;
	name: string;
	owner: string;
	ticket: string;
	token: string;
	instance: string;
	ssh: string;
	tunnel: string;
	/** controlPublicKey is null when the gateway could not read Headscale's key (the node then fetches it). */
	tailnet: { server: string; controlPublicKey: string | null };
}

/** What POST /v1/sandbox-enroll/{owner}/{instance} answers. */
export interface Enrollment {
	server: string;
	hostname: string;
	machineKey: string;
	nodeKey: string;
	authKey: string;
}

/** sessionStorage: this tab's registration (and the disco key its node uses). */
export const TRY_KEY = "kw.try";

/** The gateway's origin (no trailing slash). */
export const tryOrigin = (): string => (__KW_TRY_ORIGIN__ || location.origin).replace(/\/+$/, "");

const HEX64 = /^[0-9a-f]{64}$/;
const str = (v: unknown): v is string => typeof v === "string" && v.length > 0;

/** `x` is a registration as the gateway shapes it. */
export function validRegistration(x: unknown): x is Registration {
	if (!x || typeof x !== "object") return false;
	const r = x as Record<string, unknown>;
	const t = r.tailnet as Record<string, unknown> | undefined;
	return str(r.slot) && str(r.name) && str(r.owner) && HEX64.test(r.owner) && str(r.ticket) && str(r.token) && str(r.instance) && HEX64.test(r.instance)
		&& str(r.ssh) && str(r.tunnel) && /^wss?:\/\//.test(r.tunnel) && !!t && typeof t === "object" && str(t.server) && (t.controlPublicKey === null || str(t.controlPublicKey));
}

interface Saved { registration: Registration; discoKey?: string }

/** The saved registration of this tab, or null. */
export function loadSaved(): Saved | null {
	try {
		const v: unknown = JSON.parse(sessionStorage.getItem(TRY_KEY) ?? "null");
		const s = v as Partial<Saved> | null;
		if (!s || !validRegistration(s.registration)) return null;
		return { registration: s.registration, ...(typeof s.discoKey === "string" ? { discoKey: s.discoKey } : {}) };
	} catch {
		return null;
	}
}

/** Keep (or with null forget) this tab's registration; false where sessionStorage refuses. */
export function saveSaved(s: Saved | null): boolean {
	try {
		if (s) sessionStorage.setItem(TRY_KEY, JSON.stringify(s));
		else sessionStorage.removeItem(TRY_KEY);
		return true;
	} catch {
		return false;
	}
}

/** An error with the gateway's HTTP status (0: no answer). */
export class GatewayError extends Error {
	readonly status: number;
	readonly retryAfterMs?: number;
	constructor(status: number, message: string, retryAfterMs?: number) {
		super(message);
		this.status = status;
		this.retryAfterMs = retryAfterMs;
	}
}

async function fail(res: Response, what: string): Promise<never> {
	let detail = "";
	try {
		const j = await res.clone().json() as { error?: unknown };
		if (typeof j?.error === "string") detail = j.error;
	} catch {}
	if (!detail) detail = (await res.text().catch(() => "")).slice(0, 200);
	const retryAfter = res.headers.get("Retry-After");
	const retryAfterMs = retryAfter && /^[0-9]+$/.test(retryAfter)
		? Number(retryAfter) * 1000
		: retryAfter ? Date.parse(retryAfter) - Date.now() : NaN;
	throw new GatewayError(res.status, `${what}: ${res.status} ${res.statusText}${detail ? ` (${detail})` : ""}`,
		Number.isFinite(retryAfterMs) ? Math.max(0, retryAfterMs) : undefined);
}

/** Register this tab with the gateway: a fresh slot, name and ticket. */
export async function register(signal?: AbortSignal): Promise<Registration> {
	const url = `${tryOrigin()}/v1/workspaces/try`;
	let res: Response;
	try {
		res = await fetch(url, { method: "POST", headers: { accept: "application/json" }, signal });
	} catch (e) {
		throw new GatewayError(0, `${url}: ${(e as Error)?.message ?? e}`);
	}
	if (!res.ok) await fail(res, url);
	const j: unknown = await res.json().catch(() => null);
	if (!validRegistration(j)) throw new GatewayError(res.status, `${url}: the registration is not in the expected shape`);
	return j;
}

const delay = (ms: number, signal?: AbortSignal) => new Promise<void>((resolve, reject) => {
	const t = setTimeout(resolve, ms);
	signal?.addEventListener("abort", () => { clearTimeout(t); reject(signal.reason ?? new Error("aborted")); }, { once: true });
});

/** The enrollment's retry schedule: these waits, then the last one again, until `deadline`. */
const ENROLL_BACKOFF_MS = [1000, 2000, 3000, 5000, 8000];

/**
 * Enroll the machine on the sandbox tailnet. The gateway answers 403 (or
 * 5xx) until it sees the machine running through the tunnel: retried with
 * backoff until `opts.deadline` (Date.now() based), `onRetry` told each
 * time. Another 4xx is final.
 */
export async function enroll(r: Registration, opts: { signal?: AbortSignal; deadline: number; onRetry?: (why: string, nextMs: number) => void }): Promise<Enrollment> {
	const url = `${tryOrigin()}/v1/sandbox-enroll/${r.owner}/${r.instance}`;
	for (let attempt = 0; ; attempt++) {
		let why: string;
		try {
			const res = await fetch(url, { method: "POST", headers: { authorization: `Bearer ${r.token}`, accept: "application/json" }, signal: opts.signal });
			if (res.ok) {
				const j = await res.json().catch(() => null) as Partial<Enrollment> | null;
				if (!j || !str(j.authKey) || !str(j.hostname)) throw new GatewayError(res.status, `${url}: the enrollment lacks an auth key or a host name`);
				return { server: str(j.server) ? j.server : r.tailnet.server, hostname: j.hostname, machineKey: str(j.machineKey) ? j.machineKey : "", nodeKey: str(j.nodeKey) ? j.nodeKey : "", authKey: j.authKey };
			}
			if (res.status !== 403 && res.status < 500) await fail(res, url);
			why = `${res.status} ${res.statusText}`;
		} catch (e) {
			if (e instanceof GatewayError) throw e;
			if (opts.signal?.aborted) throw e;
			why = (e as Error)?.message ?? String(e);
		}
		const wait = ENROLL_BACKOFF_MS[Math.min(attempt, ENROLL_BACKOFF_MS.length - 1)]!;
		if (Date.now() + wait > opts.deadline) throw new GatewayError(0, `${url}: still refused after ${attempt + 1} attempts (${why})`);
		opts.onRetry?.(why, wait);
		await delay(wait, opts.signal);
	}
}
