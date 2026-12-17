// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { KernelHandle } from "../../../../js/core/index.ts";
import catalog from "./runtimes.json";
import phpCli from "../../environments/php-cli.json";
import setup from "./prepare-runtime.sh?raw";

interface Toolchain { name: string; versions: Record<string, string[]> }
const tools: Record<string, Toolchain> = catalog;
export const runtimeChoices = Object.entries(tools).map(([id, tool]) => ({id, name: tool.name, distro: Object.values(tool.versions).every(packages => !packages.length) ? "debian" : "nixos", versions: Object.keys(tool.versions)}));

export function selectedRuntime(query: URLSearchParams) {
    const id = query.get("runtime") || "";
    const tool = Object.hasOwn(tools, id) && tools[id];
    const version = query.get("version") || "";
    if (!tool || !Object.hasOwn(tool.versions, version)) return null;
    return {id, version, name: tool.name, packages: tool.versions[version]!};
}

export async function prepareRuntime(vm: KernelHandle, runtime: NonNullable<ReturnType<typeof selectedRuntime>>, write: (s: string) => void) {
    const setupArgs = runtime.id === "php" ? [phpCli[runtime.version as keyof typeof phpCli].sha256] : runtime.packages;
    const proc = await vm.spawn("/bin/bash", ["-c", setup, "runtime", runtime.id, runtime.version, ...setupArgs], {user: "user", pty: false});
    await proc.stdin.close();
    async function drain(stream: ReadableStream<Uint8Array>) {
        const decoder = new TextDecoder();
        function output(text: string) {
            write(text.replace(/[^\t\n\x20-\x7e\u00a0-\uffff]/g, "").replaceAll("\n", "\r\n"));
        }
        await stream.pipeTo(new WritableStream<Uint8Array>({
            write: bytes => output(decoder.decode(bytes, {stream: true})),
            close: () => output(decoder.decode()),
        }));
    }
    try {
        await Promise.all([drain(proc.stdout), drain(proc.stderr)]);
        const end = await proc.ended;
        if (end.type !== "exit" || end.code !== 0) throw Error("Runtime installation failed. Reopen this environment to retry.");
    } finally { await proc.close().catch(() => {}); }
    return "/home/user/projects/" + runtime.id;
}
