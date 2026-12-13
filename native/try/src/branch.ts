// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { recordBranch } from "./branch-history.ts";
import { try$ } from "./index.ts";
import { CowDisk } from "../../../js/core/block.ts";
import { KernelInstance, type KernelHandle } from "../../../js/core/instance.ts";
import { encodeSnapshot, type KernelSnapshot } from "../../../js/core/snapshot.ts";
import { WorkerKernel } from "../../../js/core/worker-host.ts";

let parentId: string | undefined;
let branchDescription: string | undefined;
type Branch = { system: string; image: string; disk: Blob; ram?: Blob; terminal?: string };
const ticket = location.hash.match(/^#branch=([a-f0-9-]{36})$/)?.[1];
export const branching = !!ticket;
let resumedTerminal: string | undefined;
export function takeTerminal() { const id = resumedTerminal; resumedTerminal = undefined; return id; }
export function rememberTerminal(id?: string) { resumedTerminal = id; }

async function capture(vm: KernelHandle, system: string, image: string, terminal?: string): Promise<Branch> {
	const worker = vm instanceof WorkerKernel ? vm : undefined;
	const local = vm instanceof KernelInstance ? vm.kernel.block.disks[vm.distro ? 1 : 0] : undefined;
	if (system !== "linux") {
		const { syncBsd } = await import("./bsdHerdr.ts");
		await syncBsd(vm);
		const disk = worker ? await worker.exportOverlay(0) : local instanceof CowDisk ? await local.exportOverlay() : null;
		if (!disk) throw new Error("This disk cannot be branched");
		return { system, image, disk };
	}
	let disk: Blob | undefined;
	const saved = await vm.snapshot({ commitTimeoutMs: 120000, async commit(snapshot, signal) {
		if (snapshot.disks.length !== 2) throw new Error("Branching requires an attached Linux data disk");
		const copy = worker ? await worker.exportDisk(0) : local instanceof CowDisk ? await local.exportParts() : null;
		if (!copy) throw new Error("The data disk could not be copied");
		signal.throwIfAborted();
		disk = new Blob(copy.parts);
	}, hold: () => "continue" });
	if (!disk) throw new Error("Branch disk capture failed");
	return { system, image, disk, ram: new Blob([encodeSnapshot(saved) as Uint8Array<ArrayBuffer>]), terminal };
}

/** Only the freshly opened same-origin window can receive this checkpoint. */
export async function newBranch(vm: KernelHandle, system: string, image: string, terminal?: string, description?: string) {
	const id = crypto.randomUUID();
	const url = new URL(location.href);
	url.searchParams.delete("id");
	url.hash = "branch=" + id;
	const child = window.open(url, "_blank");
	if (!child) throw new Error("Allow pop-ups to open a branch");
	await new Promise<void>((resolve, reject) => {
		let sent = false;
		const finish = (error?: Error) => {
			clearInterval(timer); window.removeEventListener("message", receive);
			if (error) reject(error); else resolve();
		};
		const receive = async (event: MessageEvent) => {
			if (event.origin !== location.origin || event.source !== child || event.data?.id !== id) return;
			if (event.data.type === "received" && sent) { finish(); return; }
			if (event.data.type !== "ready" || sent) return;
			sent = true;
			try {
				const state = await capture(vm, system, image, terminal);
				child.postMessage({ id, state, parent: try$.get().instance, description }, location.origin);
			} catch (e) {
				const error = e instanceof Error ? e : new Error(String(e));
				child.postMessage({ id, error: error.message }, location.origin);
				finish(error);
			}
		};
		window.addEventListener("message", receive);
		const deadline = Date.now() + 240000;
		const timer = setInterval(() => {
			if (child.closed || Date.now() > deadline) finish(new Error("Branch transfer interrupted"));
		}, 1000);
	});
}

export function receiveBranch(system: string, image: string): Promise<Branch | undefined> {
	if (!ticket) return Promise.resolve(undefined);
	const parent = window.opener as Window | null;
	if (!parent) return Promise.reject(new Error("Reopen New branch from the source sandbox"));
	return new Promise((resolve, reject) => {
		const cleanup = () => { clearTimeout(timeout); window.removeEventListener("message", receive); };
		const receive = (event: MessageEvent) => {
			if (event.origin !== location.origin || event.source !== parent || event.data?.id !== ticket) return;
			cleanup();
			const state: Branch = event.data.state;
			if (!state || state.system !== system || state.image !== image) { reject(new Error(event.data.error || "The branch image has changed")); return; }
			parent.postMessage({ id: ticket, type: "received" }, location.origin);
			parentId = event.data.parent;
			branchDescription = typeof event.data.description === "string" ? event.data.description.trim() || undefined : undefined;
			window.opener = null;
			resolve(state);
		};
		const timeout = setTimeout(() => { cleanup(); reject(new Error("The source sandbox did not send a checkpoint")); }, 240000);
		window.addEventListener("message", receive);
		parent.postMessage({ id: ticket, type: "ready" }, location.origin);
	});
}

export function branchStarted() {
	if (ticket) {
		const { name, instance } = try$.get();
		recordBranch({ id: instance, name, link: try$.get().link, search: location.search, parent: parentId, description: branchDescription, created: Date.now() });
		const url = new URL(location.href);
		url.hash = "";
		history.replaceState(history.state, "", url);
	}
}

export async function seedBranchDisk(name: string, disk: Blob, opfs: boolean, saved: KernelSnapshot) {
	const worker = new Worker(new URL("./branch-disk.worker.ts", import.meta.url), { type: "module" });
	try {
		const result = await new Promise<KernelSnapshot["disks"][number]>((resolve, reject) => {
			worker.onerror = e => reject(new Error(e.message));
			worker.onmessage = e => e.data.error ? reject(new Error(e.data.error)) : resolve(e.data.state);
			worker.postMessage({ name, disk, opfs });
		});
		// Only the writable disk changes identity: its complete contents were
		// exported while the RAM checkpoint held the parent at the same instant.
		saved.disks[1] = result;
	} finally { worker.terminate(); }
}
