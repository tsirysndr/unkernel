// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { KernelHandle } from "../../../../js/core/index.ts";
import catalog from "./runtimes.json";
import phpCli from "../../environments/php-cli.json";
import setup from "./prepare-runtime.sh?raw";

interface Toolchain { name: string; versions: Record<string, string[]> }
const tools: Record<string, Toolchain> = catalog;
const jdks = ["temurin-21.0.13.1+2.0.LTS", "temurin-17.0.21+9", "temurin-25.0.5.1+2.0.LTS"];
const otpVersions = Object.keys(catalog.otp.versions).sort((a, b) => a.localeCompare(b, "en", {numeric: true}));

function companionFor(id: string, version: string) {
    if (id === "clojure") return {key: "jdk", label: "Java JDK", versions: jdks};
    if (id === "gleam") return {key: "otp", label: "Erlang/OTP", versions: otpVersions};
    if (id === "elixir") {
        // Hex builds Elixir 1.17 and 1.18 for OTP 27, and 1.19 for both 27 and 28.
        const majors: Record<string, string[]> = {"1.17": ["27"], "1.18": ["27"], "1.19": ["27", "28"]};
        const supported = majors[version.split(".").slice(0, 2).join(".")] ?? [];
        return {key: "otp", label: "Erlang/OTP", versions: otpVersions.filter(v => supported.includes(v.split(".")[0]!))};
    }
    return null;
}

export const runtimeChoices = Object.entries(tools).map(([id, tool]) => {
    const versions = Object.keys(tool.versions);
    return {id, name: tool.name, distro: Object.values(tool.versions).every(packages => !packages.length) ? "debian" : "nixos",
        versions, companions: Object.fromEntries(versions.map(v => [v, companionFor(id, v)]))};
});

export function selectedRuntime(query: URLSearchParams) {
    const id = query.get("runtime") || "";
    const tool = Object.hasOwn(tools, id) && tools[id];
    const version = query.get("version") || "";
    if (!tool || !Object.hasOwn(tool.versions, version)) return null;
    const companion = companionFor(id, version);
    const companionVersion = companion ? query.get(companion.key) ?? companion.versions[0] : null;
    if (companion && (!companionVersion || !companion.versions.includes(companionVersion))) return null;
    return {id, version, companionVersion: companionVersion ?? null, name: tool.name, packages: tool.versions[version]!};
}

export async function prepareRuntime(vm: KernelHandle, runtime: NonNullable<ReturnType<typeof selectedRuntime>>, write: (s: string) => void) {
    let setupArgs = runtime.packages;
    if (runtime.id === "php") setupArgs = [phpCli[runtime.version as keyof typeof phpCli].sha256];
    if (runtime.companionVersion) setupArgs = [runtime.companionVersion];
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
