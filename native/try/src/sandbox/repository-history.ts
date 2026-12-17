// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { validRepository } from "./repository-address.ts";

export type RepositoryVisit = { slug: string; distro: "debian" | "nixos"; mode: "clone" | "mount"; time: number; link?: string; name?: string; branch?: string; search?: string };
const prefix = "kw.try.repository.";
const recent = new Map<string, RepositoryVisit>();

export function rememberRepository(visit: RepositoryVisit) {
    const key = visit.link || visit.slug;
    recent.set(key, visit);
    try {
        const previous = JSON.parse(localStorage.getItem(prefix + key) || "null") as RepositoryVisit | null;
        const saved = previous && previous.time > visit.time ? { ...visit, ...previous } : visit;
        localStorage.setItem(prefix + key, JSON.stringify(saved));
    } catch {
        /* session-only history */
    }
}

export function repositoryHistory(): RepositoryVisit[] {
    const rows = new Map<string, RepositoryVisit>();
    const deleted = new Set<string>();
    function add(row: RepositoryVisit) {
        if (
            typeof row.slug !== "string" ||
            !validRepository(row.slug) ||
            !["debian", "nixos"].includes(row.distro) ||
            !["clone", "mount"].includes(row.mode) ||
            !Number.isFinite(row.time)
        )
            return;
        if (row.link && !/^[a-f0-9]{32}$/.test(row.link)) return;
        const key = row.link || row.slug;
        const previous = rows.get(key);
        rows.set(key, previous && previous.time > row.time ? { ...row, ...previous } : { ...previous, ...row });
    }
    for (const row of recent.values()) add(row);
    try {
        for (const key of Object.keys(localStorage)) {
            if (!key.startsWith(prefix) && !key.startsWith("kw.try.lineage.")) continue;
            try {
                const item = JSON.parse(localStorage.getItem(key)!);
                if (key.startsWith(prefix)) add(item);
                else if (item.deletion) deleted.add(item.link);
                else if (typeof item.search === "string") {
                    const query = new URLSearchParams(item.search);
                    add({
                        slug: query.get("repo") || "",
                        distro: query.get("distro") === "nixos" ? "nixos" : "debian",
                        mode: query.get("repoMode") === "clone" ? "clone" : "mount",
                        time: item.created ?? 0,
                        ...(item.link && { link: item.link, name: item.name, search: item.search }),
                    });
                }
            } catch {
                /* Ignore a malformed history entry. */
            }
        }
    } catch {
        /* Storage can be unavailable in private browsing. */
    }
    for (const link of deleted) rows.delete(link);
    for (const row of rows.values()) if (row.link) rows.delete(row.slug);
    return [...rows.values()].sort((a, b) => b.time - a.time || a.slug.localeCompare(b.slug));
}
