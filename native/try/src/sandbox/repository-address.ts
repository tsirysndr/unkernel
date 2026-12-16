// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import extension from "../../../browser-extension/manifest.json" with { type: "json" };

const hosts = new Set(extension.content_scripts[0]!.matches.map((pattern) => new URL(pattern).hostname));

export function validRepository(slug: string): boolean {
    const [host, ...parts] = slug.split("/");
    const sourcehut = host === "git.sr.ht";
    const gitlab = host?.startsWith("gitlab.") || host === "invent.kde.org" || host === "salsa.debian.org";
    if (!host || !hosts.has(host) || slug.length > 512 || parts.length < 2 || (!gitlab && parts.length !== 2))
        return false;
    return parts.every((part, index) => {
        const pattern = sourcehut && index === 0 ? /^~[a-z0-9_][a-z0-9_.-]{0,98}$/i : /^[a-z0-9_][a-z0-9_.-]{0,99}$/i;
        return pattern.test(part);
    });
}
