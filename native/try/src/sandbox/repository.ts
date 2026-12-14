// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { KernelHandle } from "../../../../js/core/index.ts";
import mountScript from "./mount-repository.sh?raw";
import cloneScript from "./clone-repository.sh?raw";

import extension from "../../../browser-extension/manifest.json" with { type: "json" };

const hosts = new Set(extension.content_scripts[0]!.matches.map(pattern => new URL(pattern).hostname));

export async function openPublicRepository(vm: KernelHandle, slug: string, fresh: boolean, mode: "clone" | "mount", write: (text: string) => void) {
    const [host, ...parts] = slug.split("/");
    const sourcehut = host === "git.sr.ht";
    const gitlab = host?.startsWith("gitlab.") || host === "invent.kde.org" || host === "salsa.debian.org";
    if (!host || !hosts.has(host) || parts.length < 2 || (!gitlab && parts.length !== 2) ||
        slug.length > 512 || parts.some((part, i) => !(sourcehut && i === 0
            ? /^~[a-z0-9_][a-z0-9_.-]{0,98}$/i : /^[a-z0-9_][a-z0-9_.-]{0,99}$/i).test(part)))
        throw new Error("Unsupported public repository address");
    const name = parts.at(-1)!;
    const remote = "https://" + slug + (sourcehut || host === "tangled.org" ? "" : ".git");
    const args = ["-c", mode === "clone" ? cloneScript : mountScript, "open-repo", remote, name, fresh ? "new" : "resume"];
    const options = { user: "user", timeout: 300000, signal: AbortSignal.timeout(300000) };
    if (mode === "clone") {
        const session = await vm.spawn("/bin/sh", args, options);
        try {
            const decoder = new TextDecoder();
            await session.output.pipeTo(new WritableStream({
                write(chunk) {
                    // Remote progress is text. Keep terminal line updates, tabs and newlines.
                    write(decoder.decode(chunk, { stream: true }).replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g, ""));
                },
                close() { write(decoder.decode()); },
            }), { signal: options.signal });
            const end = await session.ended;
            if (end.type !== "exit" || end.code !== 0) throw new Error("Git clone failed");
        } finally {
            await session.close().catch(() => {});
        }
    } else {
        const result = await vm.exec("/bin/sh", args, options);
        if (result.exitCode !== 0) throw new Error(result.stderr.trim().slice(-500) || "Repository setup failed");
    }
    return "/home/user/repos/" + name;
}
