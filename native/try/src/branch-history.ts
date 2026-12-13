// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export interface BranchNode {
	id: string;
	name: string;
	parent?: string;
	created: number | null;
}

const prefix = "kw.try.lineage.";
const nodes = new Map<string, BranchNode>();

export function recordBranch(node: BranchNode) {
	const key = prefix + node.id;
	try {
		const existing = localStorage.getItem(key);
		if (existing && !node.parent) return;
		localStorage.setItem(key, JSON.stringify(node));
	} catch { /* A private tab can still show its current node. */ }
	nodes.set(node.id, node);
	window.dispatchEvent(new Event("try-lineage"));
}

/** Only relatives of this sandbox appear in its graph. The per-node keys let
 * simultaneous sibling tabs record both births without a shared-list race. */
export function family(id: string): BranchNode[] {
	const all = new Map(nodes);
	try {
		for (const key of Object.keys(localStorage)) {
			if (!key.startsWith(prefix)) continue;
			try {
				const n = JSON.parse(localStorage.getItem(key)!) as BranchNode;
				if (key === prefix + n.id && typeof n.name === "string") all.set(n.id, n);
			} catch {}
		}
	} catch {}
	let root = all.get(id);
	if (!root) return [];
	const ancestors = new Set<string>();
	while (root.parent && all.has(root.parent) && !ancestors.has(root.parent)) {
		ancestors.add(root.id);
		root = all.get(root.parent)!;
	}
	const children = new Map<string, BranchNode[]>();
	for (const node of all.values()) if (node.parent) {
		const siblings = children.get(node.parent) ?? [];
		siblings.push(node); children.set(node.parent, siblings);
	}
	const result: BranchNode[] = [], seen = new Set<string>();
	const queue = [root];
	for (let i = 0; i < queue.length; i++) {
		const node = queue[i]!;
		if (seen.has(node.id)) continue;
		seen.add(node.id); result.push(node);
		queue.push(...(children.get(node.id) ?? []).sort((a, b) => (a.created ?? 0) - (b.created ?? 0) || a.name.localeCompare(b.name)));
	}
	return result;
}
