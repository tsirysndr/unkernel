// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { validRepository } from "./repository-address.ts";

export type RepositoryVisit = { slug: string; distro: "debian" | "nixos"; mode: "clone" | "mount"; time: number };
const prefix = "kw.try.repository.";
const recent = new Map<string, RepositoryVisit>();

export function rememberRepository(visit: RepositoryVisit) {
    recent.set(visit.slug, visit);
    try {
        localStorage.setItem(prefix + visit.slug, JSON.stringify(visit));
    } catch {
        /* session-only history */
    }
}

export function repositoryHistory(): RepositoryVisit[] {
    const rows = new Map(recent);
    function add(row: RepositoryVisit) {
        if (
            typeof row.slug !== "string" ||
            !validRepository(row.slug) ||
            !["debian", "nixos"].includes(row.distro) ||
            !["clone", "mount"].includes(row.mode) ||
            !Number.isFinite(row.time)
        )
            return;
        if (!rows.has(row.slug) || rows.get(row.slug)!.time < row.time) rows.set(row.slug, row);
    }
    try {
        for (const key of Object.keys(localStorage)) {
            if (!key.startsWith(prefix) && !key.startsWith("kw.try.lineage.")) continue;
            try {
                const item = JSON.parse(localStorage.getItem(key)!);
                if (key.startsWith(prefix)) add(item);
                else if (typeof item.search === "string") {
                    const query = new URLSearchParams(item.search);
                    add({
                        slug: query.get("repo") || "",
                        distro: query.get("distro") === "nixos" ? "nixos" : "debian",
                        mode: query.get("repoMode") === "clone" ? "clone" : "mount",
                        time: item.created ?? 0,
                    });
                }
            } catch {
                /* Ignore a malformed history entry. */
            }
        }
    } catch {
        /* Storage can be unavailable in private browsing. */
    }
    return [...rows.values()].sort((a, b) => b.time - a.time || a.slug.localeCompare(b.slug));
}
