// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export interface BranchNode {
    id: string;
    name: string;
    parent?: string;
    description?: string;
    link?: string;
    search?: string;
    created: number | null;
    deletion?: "pending" | "done";
}

export function branchUrl(node: BranchNode): string | undefined {
    if (!node.link || !/^[a-f0-9]{32}$/.test(node.link)) return;
    const url = new URL(location.pathname, location.origin);
    url.search = node.search ?? location.search;
    url.searchParams.set("id", node.link);
    url.hash = "view";
    return url.href;
}

const prefix = "kw.try.lineage.";
const nodes = new Map<string, BranchNode>();

export function recordBranch(node: BranchNode) {
    const key = prefix + node.id;
    try {
        const existing = localStorage.getItem(key);
        if (existing && JSON.parse(existing).deletion) return;
        if (existing && !node.parent) node = { ...node, ...JSON.parse(existing), link: node.link, search: node.search };
        localStorage.setItem(key, JSON.stringify(node));
    } catch {
        /* A private tab can still show its current node. */
    }
    nodes.set(node.id, node);
    window.dispatchEvent(new Event("try-lineage"));
}

/** Only relatives of this sandbox appear in its graph. The per-node keys let
 * simultaneous sibling tabs record both births without a shared-list race. */
function readNodes() {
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
    return all;
}

export function branchByLink(link: string) {
    return [...readNodes().values()].find((node) => node.link === link);
}

export function deletedBranch(link: string | null) {
    if (!link) return;
    return [...readNodes().values()].find((node) => node.link === link && node.deletion);
}

export function markDeletion(node: BranchNode, deletion: "pending" | "done") {
    const stored = readNodes().get(node.id);
    if (!stored?.parent || stored.link !== node.link || !branchUrl(stored))
        throw new Error("Branch restore link unavailable");
    if (stored.deletion === "done") return;
    const next = { ...stored, deletion };
    localStorage.setItem(prefix + node.id, JSON.stringify(next));
    nodes.set(node.id, next);
    window.dispatchEvent(new Event("try-lineage"));
}

export function family(id: string): BranchNode[] {
    const all = readNodes();
    // Keep deleted ancestry for branches that finish registering after deletion.
    for (const [key, node] of all) {
        if (node.deletion === "done") continue;
        let parent = node.parent;
        const visited = new Set<string>();
        while (parent && all.get(parent)?.deletion === "done" && !visited.has(parent)) {
            visited.add(parent);
            parent = all.get(parent)?.parent;
        }
        if (parent !== node.parent) all.set(key, { ...node, parent });
    }
    for (const [key, node] of all) if (node.deletion === "done") all.delete(key);
    let root = all.get(id);
    if (!root) return [];
    const ancestors = new Set<string>();
    while (root.parent && all.has(root.parent) && !ancestors.has(root.parent)) {
        ancestors.add(root.id);
        root = all.get(root.parent)!;
    }
    const children = new Map<string, BranchNode[]>();
    for (const node of all.values())
        if (node.parent) {
            const siblings = children.get(node.parent) ?? [];
            siblings.push(node);
            children.set(node.parent, siblings);
        }
    const result: BranchNode[] = [],
        seen = new Set<string>();
    const queue = [root];
    for (let i = 0; i < queue.length; i++) {
        const node = queue[i]!;
        if (seen.has(node.id)) continue;
        seen.add(node.id);
        result.push(node);
        queue.push(
            ...(children.get(node.id) ?? []).sort(
                (a, b) => (a.created ?? 0) - (b.created ?? 0) || a.name.localeCompare(b.name),
            ),
        );
    }
    return result;
}
