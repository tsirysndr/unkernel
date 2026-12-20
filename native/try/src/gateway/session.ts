// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The Try Sandbox: this tab is a "tab worker" of the SSH gateway
// (PROTOCOL.md). main.tsx calls startTry() as
// soon as the page runs: the tab registers (registration.ts: with the
// URL's ?id= link to reopen that sandbox, else a fresh one, whose link then
// goes into the URL, so the address bar is the restore link), opens the
// tunnel (tunnel.ts)
// and serves the machine API over it (api.ts, sockets.ts, monitor.ts)
// against the kernel boot.ts boots and hands over with attachTry();
// terminals the gateway opens before that wait for it. The machine counts
// as running from the moment the tunnel is up. Once it is, the tab enrolls
// on the sandbox tailnet (registration.ts enroll(), retried while the
// gateway does not see the machine yet) and boot.ts gets the node's spec
// from tryTailscaleSpec() (the gateway's keys, not the URL's: config.ts's
// guard does not apply): the login server and its key from the
// registration, the auth key, host name and node keys from the enrollment.
// The node's events go through onTryTailscaleEvent() to the bar's tailnet
// facts; only the node's disco key is saved (localStorage, per link).
// A reconnect uses the tab's existing registration and ticket. The
// address stays visible if that registration expires. The guest's data
// disk is the sandbox's own, named by its link (tryDataDiskName(); boot.ts
// waits for it), so a restored sandbox gets its files back and two tabs
// never share one disk. The view (try$, useTry()) drives the page's bar
// (TryApp.tsx): the ssh command, the tunnel's state, the tailnet name and
// address, the link; its terminal takes the kernel from `vm`.
import dockerStorage from "../services/docker-storage.sh?raw";
import {
    loadTailscale,
    type KernelHandle,
    type TailscaleEvent,
    type TailscaleSpec,
} from "../../../../js/core/index.ts";
import type { TryConfig } from "../app/config.ts";
import { createStore, useStoreValue } from "../app/store.ts";
import { handleRequest } from "./api.ts";
import { Machine } from "./machine.ts";
import { bootSlot, commitSlot } from "../branches/local-snapshot.ts";
import { recordBranch } from "../branches/branch-history.ts";
import { installPrompt } from "../sandbox/prompt.ts";
import {
    deviceCommand,
    discoKeyFor,
    enroll,
    GatewayError,
    LINK_RE,
    register,
    saveDiscoKey,
    SandboxBusy,
    type Enrollment,
    type Registration,
} from "./registration.ts";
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
    /** The sandbox's link (registration.ts), once registered; the URL's ?id= carries it. */
    link: string;
    /** The URL named a sandbox and this load reopens it (the gateway knew the link). */
    restored: boolean;
    /** Registering with the URL's link (not done yet). */
    restoring: boolean;
    /** The URL's sandbox is open in another tab (the gateway's 409): the bar offers Reload. */
    stillOpen: boolean;
}

export const try$ = createStore<TryView>({
    phase: "off",
    name: "",
    ssh: "",
    host: "",
    instance: "",
    tailnet: { state: "waiting", hostname: "", ip: "" },
    vm: null,
    link: "",
    restored: false,
    restoring: false,
    stillOpen: false,
});

/** A field of the try view; the component re-renders when it changes. */
export function useTry<U>(select: (v: TryView) => U): U {
    return useStoreValue(try$, select);
}

/** The terminal's size (TryApp.tsx keeps it current): the kernel's console size at boot (boot.ts). */
export const termSize = { cols: 80, rows: 24 };

const set = (p: Partial<TryView>) => try$.set(p);

const setTailnet = (p: Partial<TryView["tailnet"]>) => try$.set((v) => ({ tailnet: { ...v.tailnet, ...p } }));

/** The host log: the browser console (the terminal shows what matters through bootLine()). */
export const log = (m: string): void => {
    if (!m.startsWith("[tailscale]")) console.log(m);
};

// React mounts the terminal before boot.ts starts the kernel. Use the boot
// callback so chunks emitted before the kernel handle is ready still reach it.
let bootOutput: ((bytes: Uint8Array) => void) | undefined;

export function onTryBootOutput(write: (bytes: Uint8Array) => void): () => void {
    bootOutput = write;
    return () => {
        if (bootOutput === write) bootOutput = undefined;
    };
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
// Allow the gateway to reap even a tab closed before its tunnel opened
// (120-second pending ticket plus the 10-second reaper interval).
const RESTORE_TIMEOUT_MS = 135_000;
const RESTORE_BACKOFF_MS = [750, 2000, 5000, 10_000];

/** The data disk of a sandbox: a store of its own, named by the link (js/web/disk.ts: kwdisk/<name>-v1, kwdisk:<name>-v1). */
export const dataDiskNameFor = (link: string): string => `kwdata-try-${link.slice(0, 16)}`;
const PRIVKEY = /^privkey:[0-9a-f]{64}$/i;
const MKEY = /^mkey:[0-9a-f]{64}$/i;

let started = false;
let reg: Registration | null = null;

export async function networkCommand() {
    if (!reg) throw new Error("Waiting for sandbox registration");
    return deviceCommand(reg);
}

let box: Machine | null = null;
let tunnel: Tunnel | null = null;
let pendingVm: KernelHandle | null = null;

type BsdFacts = { system: "freebsd" | "netbsd" | "openbsd"; memoryMiB: number; diskBytes: number };
let bsdGuest = false;
let machineFacts = { cpus: 1, memoryMiB: 0, diskBytes: 0 };
const online = deferred<void>();
const pageClosed = deferred<void>();
/** The sandbox's link, once registered (boot.ts names the data disk by it). */
const linkReady = deferred<string>();
const encoder = new TextEncoder();
/** The enrollment (null: given up), once; tryTailscaleSpec() waits for it. */
const enrolled = deferred<{ reg: Registration; e: Enrollment } | null>();

function deferred<T>(): { promise: Promise<T>; resolve: (v: T) => void; done: boolean } {
    const d = { done: false } as { promise: Promise<T>; resolve: (v: T) => void; done: boolean };
    d.promise = new Promise<T>((r) => {
        d.resolve = (v) => {
            d.done = true;
            r(v);
        };
    });
    return d;
}

const hostOf = (ssh: string) => ssh.split("@")[1]?.trim() ?? "";

const delay = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** The sandbox link in this page's URL (?id=), or null. */
function linkFromUrl(): string | null {
    const id = new URLSearchParams(location.search).get("id");
    return id && LINK_RE.test(id) ? id : null;
}

/**
 * Put the sandbox's link and the image it boots in the URL (the other
 * parameters stay): the address bar is the restore link, distro included.
 */
function setUrlLink(link: string, distro: string): void {
    try {
        const u = new URL(location.href);
        if (u.searchParams.get("id") === link && u.searchParams.get("distro") === distro) return;
        u.searchParams.set("id", link);
        u.searchParams.set("distro", distro);
        history.replaceState(history.state, "", u.href);
    } catch {}
}

/** A line of the boot's terminal (TryApp.tsx) and the host log. */
function bootLine(m: string): void {
    log(m);
    writeTryBootOutput(encoder.encode(`\x1b[90m${m}\x1b[0m\r\n`));
}

/** boot.ts: the data disk's store name for this sandbox, once the link is known (never the page's kwdata disk). */
export function tryDataDiskName(): Promise<string> {
    return linkReady.promise.then(link => dataDiskNameFor(link) + bootSlot(link));
}

/** main.tsx: register, open the tunnel and serve (once). */
export function startTry(cfg: TryConfig, bsd?: BsdFacts): void {
    bsdGuest = !!bsd;
    if (cfg.distroWhy) log(`[try] ${cfg.distroWhy}`);
    machineFacts = bsd
        ? { cpus: cfg.cpus, ...bsd }
        : { cpus: cfg.cpus, memoryMiB: cfg.memMiB, diskBytes: cfg.dataSizeGiB * 1073741824 };
    if (started) {
        if (box && reg) box.info = Machine.infoFrom(reg, machineFacts);
        return;
    }
    started = true;
    // A deliberate close lets the gateway release this slot promptly. The link survives.
    addEventListener("pagehide", () => {
        pageClosed.resolve();
        tunnel?.stop(1000, "tab closing");
    });
    void (async () => {
        const id = linkFromUrl();
        const r = await obtainRegistration(id);
        if (pageClosed.done) return;
        const restored = !!id && r.link === id;
        if (location.hash === "#view" && !restored) {
            set({ phase: "failed", error: "The saved branch is no longer registered." });
            return;
        }
        setUrlLink(r.link, bsd?.system ?? cfg.distro.name);
        if (!location.hash.startsWith("#branch="))
            recordBranch({
                id: r.instance,
                name: r.name,
                link: r.link,
                search: location.search,
                created: restored ? null : Date.now(),
            });
        set({ link: r.link, restored, restoring: false });
        linkReady.resolve(r.link);
        const disk = `${dataDiskNameFor(r.link)} (${cfg.worker ? "OPFS" : "IndexedDB"})`;
        if (bsd) bootLine(`[host] Sandbox ${r.name}; its changed disk blocks are saved in this browser`);
        else if (restored) bootLine(`[host] Reopening sandbox ${r.name} and its disk ${disk}: your files are back`);
        else if (id)
            bootLine(
                `[host] The link named no sandbox the gateway knows: a new sandbox, ${r.name}, with a new disk ${disk}`,
            );
        else
            bootLine(
                `[host] New sandbox ${r.name}; its disk is ${disk}. The address bar is its link: open it later for the same name and files`,
            );
        serve(r);
        void enrollLoop();
    })();
}

/** A registration, retried with backoff (the gateway rate-limits per IP); `restore`: the URL's sandbox link. */
async function obtainRegistration(restore: string | null): Promise<Registration> {
    set({ phase: "registering", error: undefined, restoring: !!restore, stillOpen: false });
    const since = Date.now();
    for (let attempt = 0; ; attempt++) {
        try {
            const r = await register(restore ? { restore } : {});
            log(
                `[try] registered as ${r.name} (${r.ssh}; link ${r.link}${restore ? (r.link === restore ? ", restored" : ", the link was unknown") : ""})`,
            );
            set({ stillOpen: false });
            return r;
        } catch (e) {
            if (restore && (e instanceof SandboxBusy || (e instanceof GatewayError && e.status === 409))) {
                const remaining = RESTORE_TIMEOUT_MS - (Date.now() - since);
                if (remaining <= 0) {
                    set({
                        phase: "failed",
                        error: "Sandbox is still busy. Close any other tab using it, then retry.",
                        stillOpen: true,
                    });
                    return new Promise<Registration>(() => {});
                }
                set({ phase: "registering", error: undefined, stillOpen: false });
                const wait = RESTORE_BACKOFF_MS[Math.min(attempt, RESTORE_BACKOFF_MS.length - 1)]!;
                await delay(Math.min(remaining, wait));
                continue;
            }
            const backoff = REGISTER_BACKOFF_MS[Math.min(attempt, REGISTER_BACKOFF_MS.length - 1)]!;
            const limited = e instanceof GatewayError && e.status === 429;
            const wait = limited ? Math.max(backoff, e.retryAfterMs ?? 60_000) : backoff;
            const why = limited
                ? `Too many registrations. Retrying in ${Math.ceil(wait / 1000)} seconds.`
                : ((e as Error)?.message ?? String(e));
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
    set({
        phase: "connecting",
        name: r.name,
        ssh: r.ssh,
        host: hostOf(r.ssh),
        instance: r.instance,
        error: undefined,
        offlineSince: undefined,
    });
    const b = box;
    const url = new URL(r.tunnel);
    url.searchParams.set("ticket", r.ticket);
    const t = new Tunnel(
        url.href,
        { request: (req) => handleRequest(b, req), open: (sock) => handleOpen(b, sock) },
        { log, onState: (s, d) => onTunnel(t, s, d) },
    );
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
    set({
        phase: "offline",
        offlineSince: since,
        error: d.refused ? "the gateway refused the tunnel" : "the tunnel closed; reconnecting",
    });
    if (d.refused && Date.now() - since >= GRACE_MS) {
        tunnel = null;
        t.stop(1000, "registration unavailable");
        set({ phase: "expired", error: "Reload to reopen this sandbox" });
    }
}

/** Enroll on the tailnet once this tab's tunnel is up. */
async function enrollLoop(): Promise<void> {
    await online.promise;
    const r = reg!;
    setTailnet({ state: "enrolling", error: undefined });
    try {
        const e = await enroll(r, { deadline: Date.now() + ENROLL_MAX_MS });
        enrolled.resolve({ reg: r, e });
    } catch (err) {
        const why = (err as Error)?.message ?? String(err);
        setTailnet({ state: "failed", error: why });
        enrolled.resolve(null);
    }
}

/** A fresh "privkey:" (the node's disco key, kept per sandbox link so a reload keeps its paths). */
function newPrivKey(): string {
    return `privkey:${Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

/**
 * boot.ts: the `net.tailscale` spec from the enrollment (null: not enrolled
 * in time, or the client's module did not load; the boot goes on with Wisp
 * only). The login server and its key come from the registration.
 */
export async function tryTailscaleSpec(): Promise<TailscaleSpec | null> {
    // Once the tunnel is up, let enrollment finish its retries before starting the NIC.
    const connected = await Promise.race([
        online.promise.then(() => true),
        delay(BOOT_ENROLL_WAIT_MS).then(() => false),
    ]);
    const got = connected ? await enrolled.promise : null;
    if (!got) return null;
    try {
        await loadTailscale();
    } catch (e) {
        const why = `the Tailscale module did not load (${(e as Error)?.message ?? e})`;
        setTailnet({ state: "failed", error: why });
        return null;
    }
    const { reg: r, e } = got;
    // The disco key per sandbox link (localStorage), so a restored sandbox's node keeps its paths.
    let discoKey = discoKeyFor(r.link);
    if (!discoKey) saveDiscoKey(r.link, (discoKey = newPrivKey()));
    const server = (r.tailnet.server || e.server).replace(/\/+$/, "");
    const keyed = PRIVKEY.test(e.machineKey) && PRIVKEY.test(e.nodeKey);
    setTailnet({ state: "joining" });
    return {
        controlURL: server,
        ...(r.tailnet.controlPublicKey && MKEY.test(r.tailnet.controlPublicKey)
            ? { controlPublicKey: r.tailnet.controlPublicKey }
            : {}),
        authKey: e.authKey,
        hostname: e.hostname,
        ...(keyed ? { state: { machineKey: e.machineKey, nodeKey: e.nodeKey, discoKey, controlURL: server } } : {}),
    };
}

/** boot.ts createKernel's onTailscale: the bar's tailnet facts (the node's state is the gateway's, nothing is saved). */
export function onTryTailscaleEvent(e: TailscaleEvent): void {
    if (e.type !== "status") return;
    const st = e.status;
    const ip = st.addresses.find((a) => !a.includes(":")) ?? st.addresses[0] ?? "";
    switch (st.state) {
        case "running":
            setTailnet({
                state: "running",
                hostname: st.name.replace(/\.$/, ""),
                ip: ip.split("/")[0]!,
                error: undefined,
            });
            break;
        case "stopped":
        case "logged-out":
            setTailnet({ state: "off", error: st.error });
            break;
        default:
            setTailnet({ state: "joining", ...(st.error ? { error: st.error } : {}) });
    }
}

const prepared = new WeakMap<KernelHandle, Promise<KernelHandle>>();

/**
 * The kernel once the guest is set up for try mode (prompt.ts, once per
 * kernel): what the desktop's terminals (boot.ts) and the gateway's
 * (machine.ts ready()) wait for before they spawn a shell.
 */
export function tryGuestReady(vm: KernelHandle): Promise<KernelHandle> {
    if (bsdGuest) return Promise.resolve(vm);
    let p = prepared.get(vm);
    if (!p) {
        p = installPrompt(vm, log).then(async () => {
            if ((new URLSearchParams(location.search).get("distro") || "debian") === "debian") {
                try {
                    const result = await vm.exec("/bin/bash", ["-c", dockerStorage], { user: "root", timeout: 120000 });
                    if (result.exitCode !== 0) log("[try] Docker storage: " + result.stderr.trim());
                } catch (error) { log("[try] Docker storage: " + String(error)); }
            }
            return vm;
        });
        prepared.set(vm, p);
    }
    return p;
}

/** boot.ts: the kernel runs (the gateway's waiting terminals get their shells once the guest is set up). */
export function attachTry(vm: KernelHandle): void {
    commitSlot(try$.get().link);
    document.documentElement.dataset.editResources = "1";
    window.parent.dispatchEvent(new Event("sandbox-shell-availability"));
    pendingVm = vm;
    set({ vm });
    box?.attach(vm, tryGuestReady(vm));
    if (enrolled.done) {
        if (!vm.tailscale) setTailnet({ state: "failed", error: "the SDK started no Tailscale node" });
    } else {
        // Still enrolling when the kernel came up: the node was not part of this boot.
        void enrolled.promise.then((got) => {
            if (got && !vm.tailscale)
                setTailnet({ state: "failed", error: "enrolled after the boot: reboot to join the tailnet" });
        });
    }
    void vm.exited.then(() => {
        if (try$.get().vm === vm) {
            delete document.documentElement.dataset.editResources;
            window.parent.dispatchEvent(new Event("sandbox-shell-availability"));
        }
        if (try$.get().tailnet.state === "running") setTailnet({ state: "off" });
    });
}

/** Put `text` on the clipboard (the Clipboard API, secure contexts); false where the page cannot. */
export async function copy(text: string): Promise<boolean> {
    try {
        if (navigator.clipboard?.writeText && isSecureContext) {
            await navigator.clipboard.writeText(text);
            return true;
        }
    } catch {}
    return false;
}

export function detachTry() {
    pendingVm = null;
    box?.detach();
    set({ vm: null });
}
