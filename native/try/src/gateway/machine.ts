// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The one machine a tab worker serves (api.ts, sockets.ts, monitor.ts): its
// identity from the registration (registration.ts), the kernel handle once
// boot.ts has it (ready() waits for it: the gateway's terminals may come
// while the guest still boots), the console's last 32 KiB with a running
// offset and a run id (the /logs endpoint's x-log-run and x-log-offset, as
// js/workerd/sandbox.js keeps them), the tailnet address once the node has
// one, and the machine's status as the gateway reads it.
import type { JitStats, KernelHandle } from "../../../../js/core/index.ts";
import type { Registration } from "./registration.ts";

/** How much console output is kept for /logs. */
const LOG_KEEP = 32768;
/** Reported as the time left: the tab is the lifecycle, so plenty. */
const REMAINING_S = 365 * 86400;

export interface MachineInfo {
    system?: string;
    instance: string;
    owner: string;
    name: string;
    /** The node id the gateway may pin with x-unkernel-node. */
    node: string;
    token: string;
    cpus: number;
    memoryMiB: number;
    diskBytes: number;
}

/** The machine's status object (GET /v1/ssh-machines/{owner}, GET /v1/machines/{id}). */
export interface MachineStatus {
    id: string;
    parent_id: null;
    name: string;
    cpus: number;
    memory_mib: number;
    network: { hostname: string; ip: string } | null;
    state: "running" | "exited";
    /**
     * kwemu's JIT tier, as KW.jitStats() reports it (the SDK's JitStats:
     * enabled, requested, compiled, live, maxLive, freed, failed, compileMs,
     * bytes, ...), so the gateway can see that the JIT runs and compiles;
     * null before the kernel runs.
     */
    jit: JitStats | null;
    can_share: false;
    can_branch: false;
    disk_bytes: number;
    remaining_seconds: number;
}

export class Machine {
    info: MachineInfo;
    vm: KernelHandle | null = null;
    /** The kernel exited (the status says so). */
    exited = false;
    /** Why the machine is not running yet, or anymore (503 bodies). */
    note = "the guest is booting";
    readonly run = Date.now();
    /** Console bytes since boot (the first LOG_KEEP may have been dropped). */
    offset = 0;
    output = new Uint8Array();
    #ready: Promise<KernelHandle>;
    #resolveReady!: (vm: KernelHandle) => void;
    #offOutput: (() => void) | null = null;

    constructor(info: MachineInfo) {
        this.info = info;
        this.#ready = new Promise<KernelHandle>((r) => {
            this.#resolveReady = r;
        });
    }

    /** The registration's part of the info (a re-registration changes it). */
    static infoFrom(r: Registration, machine: { cpus: number; memoryMiB: number; diskBytes: number }): MachineInfo {
        return {
            instance: r.instance,
            owner: r.owner,
            name: r.name,
            node: r.slot.replace(/^tab-/, "").padEnd(32, "0").slice(0, 32),
            token: r.token,
            ...machine,
        };
    }

    /** The kernel handle, once boot.ts has one; rejects never (the gateway's requests time out on their own). */
    ready(): Promise<KernelHandle> {
        return this.#ready;
    }

    detach(): void {
        this.#offOutput?.();
        this.#offOutput = null;
        this.vm = null;
        this.exited = false;
        this.note = "restoring snapshot";
        this.output = new Uint8Array();
        this.offset = 0;
        this.#ready = new Promise(resolve => { this.#resolveReady = resolve; });
    }

    /** boot.ts: the kernel runs; `prepared` (the guest's setup, prompt.ts) settles before terminals are spawned. */
    attach(vm: KernelHandle, prepared: Promise<unknown> = Promise.resolve()): void {
        this.vm = vm;
        this.exited = false;
        this.#offOutput?.();
        this.#offOutput = vm.onOutput((bytes) => this.#log(bytes));
        void vm.exited.then((r) => {
            if (this.vm !== vm) return;
            this.exited = true;
            this.note = `kernel stopped (${r.reason ?? `code ${r.code}`})`;
        });
        void prepared.then(
            () => { if (this.vm === vm) this.#resolveReady(vm); },
            () => { if (this.vm === vm) this.#resolveReady(vm); },
        );
    }

    #log(bytes: Uint8Array): void {
        this.offset += bytes.length;
        const tail = bytes.subarray(Math.max(0, bytes.length - LOG_KEEP));
        const previous = this.output.subarray(Math.max(0, this.output.length + tail.length - LOG_KEEP));
        const next = new Uint8Array(previous.length + tail.length);
        next.set(previous);
        next.set(tail, previous.length);
        this.output = next;
    }

    /** The node's name and address on the tailnet, or null. */
    network(): { hostname: string; ip: string } | null {
        const st = this.vm?.tailscale?.status();
        const ip = st?.addresses.find((a) => !a.includes(":")) ?? st?.addresses[0];
        return st && ip ? { hostname: st.name.replace(/\.$/, ""), ip: ip.split("/")[0]! } : null;
    }

    /** Running from the moment the tunnel is up (the guest may still boot); exited once the kernel stopped. */
    status(): MachineStatus {
        const i = this.info;
        let jit: JitStats | null = null;
        let cpus = i.cpus;
        try {
            const stats = this.vm?.stats();
            jit = stats?.jit ?? null;
            cpus = stats?.cpus ?? cpus;
        } catch {
            /* The guest may still be starting. */
        }
        return {
            id: i.instance,
            parent_id: null,
            name: i.name,
            cpus,
            memory_mib: i.memoryMiB,
            network: this.network(),
            state: this.exited ? "exited" : "running",
            jit,
            can_share: false,
            can_branch: false,
            disk_bytes: i.diskBytes,
            remaining_seconds: REMAINING_S,
        };
    }

    /**
     * The log as sandbox.js serves it: from `offset` of run `run` (else the
     * whole buffer); with `follow` and nothing new, after a 500 ms wait.
     */
    async logs(
        run: string | null,
        offsetParam: string | null,
        follow: boolean,
    ): Promise<{ bytes: Uint8Array; run: string; offset: number }> {
        let offset = Number(offsetParam);
        if (run !== String(this.run) || !Number.isSafeInteger(offset) || offset > this.offset)
            offset = this.offset - this.output.length;
        if (follow && offset === this.offset) await new Promise((r) => setTimeout(r, 500));
        offset = Math.max(this.offset - this.output.length, offset);
        return { bytes: this.output.slice(offset - (this.offset - this.output.length)), run: String(this.run), offset };
    }
}
