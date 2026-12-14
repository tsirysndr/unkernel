// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { KernelHandle } from "../../../../js/core/index.ts";
import mountScript from "./mount-repository.sh?raw";

import cloneScript from "./clone-repository.sh?raw";

export async function openPublicRepository(vm: KernelHandle, slug: string, fresh: boolean, mode: "clone" | "mount") {
    const [host, ...parts] = slug.split("/");
    if (!["github.com", "gitlab.com", "tangled.org"].includes(host!) ||
        parts.length < 2 || (host !== "gitlab.com" && parts.length !== 2) ||
        slug.length > 512 || parts.some(part => !/^[a-z0-9_][a-z0-9_.-]{0,99}$/i.test(part)))
        throw new Error("Unsupported public repository address");
    const name = parts.at(-1)!;
    const remote = "https://" + slug + (host === "tangled.org" ? "" : ".git");
    const result = await vm.exec("/bin/sh", ["-c", mode === "clone" ? cloneScript : mountScript, "open-repo", remote, name, fresh ? "new" : "resume"], {
        user: "user", timeout: 300000, signal: AbortSignal.timeout(300000),
    });
    if (result.exitCode !== 0) throw new Error(result.stderr.trim().slice(-500) || "Repository setup failed");
    return "/home/user/repos/" + name;
}
