// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Try mode's identity with the SSH gateway (native/examples/try/PROTOCOL.md,
// Registration and Tailnet): the registration (POST /v1/workspaces/try: the
// tab's slot, its name, the owner key, the tunnel ticket, the bearer token
// the gateway sends back, the machine id, the ssh command, the tunnel URL
// and the sandbox's link: 32 hex digits that name the sandbox for later.
// Registering with `restore: <link>` gives the same name, owner, instance
// and link back while the sandbox is known and not open (409 while it is);
// an unknown link gets a fresh sandbox with a new link. The page keeps the
// link in its URL (?id=), nothing in sessionStorage. Then the tailnet
// enrollment (POST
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
    /** The sandbox's link (32 hex): `restore` in a later registration, the page's ?id=, the data disk's name. */
    link: string;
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

/** localStorage: the node's disco key per sandbox link, { "<link>": "privkey:<hex>" } (the newest DISCO_KEEP kept). */
export const DISCO_KEY = "kw.try.disco";
const DISCO_KEEP = 20;
/** A sandbox link, as the gateway makes them. */
export const LINK_RE = /^[0-9a-f]{32}$/;

/** The gateway's origin (no trailing slash). */
export const tryOrigin = (): string => (__KW_TRY_ORIGIN__ || location.origin).replace(/\/+$/, "");

const HEX64 = /^[0-9a-f]{64}$/;

const str = (v: unknown): v is string => typeof v === "string" && v.length > 0;

/** `x` is a registration as the gateway shapes it. */
export function validRegistration(x: unknown): x is Registration {
    if (!x || typeof x !== "object") return false;
    const r = x as Record<string, unknown>;
    const t = r.tailnet as Record<string, unknown> | undefined;
    return (
        str(r.slot) &&
        str(r.name) &&
        str(r.owner) &&
        HEX64.test(r.owner) &&
        str(r.ticket) &&
        str(r.token) &&
        str(r.instance) &&
        HEX64.test(r.instance) &&
        str(r.ssh) &&
        str(r.tunnel) &&
        /^wss?:\/\//.test(r.tunnel) &&
        str(r.link) &&
        LINK_RE.test(r.link) &&
        !!t &&
        typeof t === "object" &&
        str(t.server) &&
        (t.controlPublicKey === null || str(t.controlPublicKey))
    );
}

/** The disco key saved for `link`, or null. */
export function discoKeyFor(link: string): string | null {
    try {
        const v = JSON.parse(localStorage.getItem(DISCO_KEY) ?? "{}") as Record<string, unknown>;
        const k = v && typeof v === "object" ? v[link] : undefined;
        return typeof k === "string" && /^privkey:[0-9a-f]{64}$/i.test(k) ? k : null;
    } catch {
        return null;
    }
}

/** Keep the disco key of `link` (the newest DISCO_KEEP links stay); false where localStorage refuses. */
export function saveDiscoKey(link: string, key: string): boolean {
    try {
        let v: Record<string, string> = {};
        try {
            const j = JSON.parse(localStorage.getItem(DISCO_KEY) ?? "{}") as unknown;
            if (j && typeof j === "object") v = j as Record<string, string>;
        } catch {}
        delete v[link];
        const entries = Object.entries(v).slice(-(DISCO_KEEP - 1));
        entries.push([link, key]);
        localStorage.setItem(DISCO_KEY, JSON.stringify(Object.fromEntries(entries)));
        return true;
    } catch {
        return false;
    }
}

export class SandboxBusy extends Error {}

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
        const j = (await res.clone().json()) as { error?: unknown };
        if (typeof j?.error === "string") detail = j.error;
    } catch {}
    if (!detail) detail = (await res.text().catch(() => "")).slice(0, 200);
    const retryAfter = res.headers.get("Retry-After");
    const retryAfterMs =
        retryAfter && /^[0-9]+$/.test(retryAfter)
            ? Number(retryAfter) * 1000
            : retryAfter
              ? Date.parse(retryAfter) - Date.now()
              : NaN;
    throw new GatewayError(
        res.status,
        `${what}: ${res.status} ${res.statusText}${detail ? ` (${detail})` : ""}`,
        Number.isFinite(retryAfterMs) ? Math.max(0, retryAfterMs) : undefined,
    );
}

/**
 * Register this tab with the gateway: a fresh slot, name, ticket and link,
 * or with `restore` the sandbox that link names (its name, owner, instance
 * and link again; a GatewayError 409 while it is open elsewhere; a fresh
 * sandbox when the link is unknown).
 */
export async function register({
    restore,
    signal,
}: { restore?: string; signal?: AbortSignal } = {}): Promise<Registration> {
    const url = `${tryOrigin()}/v1/workspaces/try`;
    let res: Response;
    try {
        res = await fetch(url, {
            method: "POST",
            signal,
            headers: {
                accept: "application/json",
                ...(restore ? { "content-type": "application/json", prefer: "sandbox-status" } : {}),
            },
            ...(restore ? { body: JSON.stringify({ restore }) } : {}),
        });
    } catch (e) {
        throw new GatewayError(0, `${url}: ${(e as Error)?.message ?? e}`);
    }
    if (!res.ok) await fail(res, url);
    const j: unknown = await res.json().catch(() => null);
    if (restore && res.status === 200 && (j as { state?: string } | null)?.state === "busy") throw new SandboxBusy();
    if (!validRegistration(j))
        throw new GatewayError(res.status, `${url}: the registration is not in the expected shape`);
    return j;
}

const delay = (ms: number, signal?: AbortSignal) =>
    new Promise<void>((resolve, reject) => {
        const t = setTimeout(resolve, ms);
        signal?.addEventListener(
            "abort",
            () => {
                clearTimeout(t);
                reject(signal.reason ?? new Error("aborted"));
            },
            { once: true },
        );
    });

/** A browser profile proves network membership separately from a tab's SSH token. */
export function browserNetwork(slot = "membership"): Promise<string> {
    // A read/write transaction serializes first use even across browser processes.
    return new Promise((resolve, reject) => {
        const open = indexedDB.open("kw.try.network", 1);
        open.onupgradeneeded = () => open.result.createObjectStore("credentials");
        open.onerror = () => reject(open.error);
        open.onsuccess = () => {
            const db = open.result;
            const tx = db.transaction("credentials", "readwrite");
            const store = tx.objectStore("credentials");
            const get = store.get(slot);
            let secret: string;
            get.onsuccess = () => {
                if (typeof get.result === "string" && HEX64.test(get.result)) {
                    secret = get.result;
                } else {
                    secret = Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) =>
                        b.toString(16).padStart(2, "0"),
                    ).join("");
                    store.put(secret, slot);
                }
            };
            tx.oncomplete = () => {
                db.close();
                resolve(secret);
            };
            tx.onabort = () => {
                db.close();
                reject(tx.error ?? new Error("Browser network storage unavailable"));
            };
        };
    });
}

/** The enrollment's retry schedule: these waits, then the last one again, until `deadline`. */
const ENROLL_BACKOFF_MS = [1000, 2000, 3000, 5000, 8000];

function membership(r: Registration) {
    const isolated = "kw.try.isolated." + r.link;
    if (new URLSearchParams(location.search).has("shared-copy")) localStorage.setItem(isolated, "1");
    return browserNetwork(localStorage.getItem(isolated) ? isolated : "membership");
}

export async function deviceCommand(r: Registration): Promise<string> {
    const origin = new URL(tryOrigin(), location.href).origin;
    if (!/^https:\/\/[a-z0-9.-]+(:[0-9]+)?$/i.test(origin)) throw new Error("HTTPS is required");
    const response = await fetch(origin + "/v1/sandbox-enroll/" + r.owner + "/" + r.instance + "/device", {
        method: "POST", cache: "no-store", signal: AbortSignal.timeout(15000),
        headers: { authorization: "Bearer " + r.token, "X-Unkernel-Browser-Network": await membership(r) },
    });
    if (response.status === 429) throw new Error("Wait 30 seconds before generating another command.");
    if (!response.ok) throw new Error("Could not authorize this device. Check the sandbox network and retry.");
    const { authKey, server } = await response.json();
    if (typeof authKey !== "string" || !/^[a-zA-Z0-9_-]+$/.test(authKey) || server !== origin)
        throw new Error("Invalid device invitation");
    // The outer pipeline also parses in Fish, which has no POSIX here-documents.
    // Pass the key on stdin. Keep it out of the helper process arguments.
    return `printf '%s\\n' '${server}' '${authKey}' | sh -c 'export UNKERNEL_CALLER="$(ps -p "$PPID" -o comm=)"; exec 3<&0; curl -fsSL "$1" 3<&- | sh' sh '${origin}/try/join-network.sh'`;
}

/**
 * Enroll the machine on the sandbox tailnet. The gateway answers 403 (or
 * 5xx) until it sees the machine running through the tunnel: retried with
 * backoff until `opts.deadline` (Date.now() based), `onRetry` told each
 * time. Another 4xx is final.
 */
export async function enroll(
    r: Registration,
    opts: { signal?: AbortSignal; deadline: number; onRetry?: (why: string, nextMs: number) => void },
): Promise<Enrollment> {
    const url = `${tryOrigin()}/v1/sandbox-enroll/${r.owner}/${r.instance}`;
    const network = await membership(r);
    for (let attempt = 0; ; attempt++) {
        let why: string;
        try {
            const res = await fetch(url, {
                method: "POST",
                headers: {
                    authorization: `Bearer ${r.token}`,
                    "X-Unkernel-Browser-Network": network,
                    accept: "application/json",
                },
                signal: opts.signal
                    ? AbortSignal.any([opts.signal, AbortSignal.timeout(12000)])
                    : AbortSignal.timeout(12000),
            });
            if (res.ok) {
                const j = (await res.json().catch(() => null)) as Partial<Enrollment> | null;
                if (!j || !str(j.authKey) || !str(j.hostname))
                    throw new GatewayError(res.status, `${url}: the enrollment lacks an auth key or a host name`);
                return {
                    server: str(j.server) ? j.server : r.tailnet.server,
                    hostname: j.hostname,
                    machineKey: str(j.machineKey) ? j.machineKey : "",
                    nodeKey: str(j.nodeKey) ? j.nodeKey : "",
                    authKey: j.authKey,
                };
            }
            if (res.status !== 403 && res.status < 500) await fail(res, url);
            why = `${res.status} ${res.statusText}`;
        } catch (e) {
            if (e instanceof GatewayError) throw e;
            if (opts.signal?.aborted) throw e;
            why = (e as Error)?.message ?? String(e);
        }
        const wait = ENROLL_BACKOFF_MS[Math.min(attempt, ENROLL_BACKOFF_MS.length - 1)]!;
        if (Date.now() + wait > opts.deadline)
            throw new GatewayError(0, `${url}: still refused after ${attempt + 1} attempts (${why})`);
        opts.onRetry?.(why, wait);
        await delay(wait, opts.signal);
    }
}
