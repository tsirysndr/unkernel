// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { WTerm } from "@wterm/dom";
import { GhosttyCore } from "@wterm/ghostty";
import { spawnLoginPty } from "../../../../js/core/tty.ts";
import type { KernelHandle, Pty } from "../../../../js/core/index.ts";
import { try$, tryGuestReady } from "../gateway/session.ts";
import { bindTerminal, setTermFont, TERM_OPTIONS, termPixels } from "./term.ts";

import launchCursor from "./launch-cursor.sh?raw";

const codingTools = new Map([
    ["Claude", "claude"], ["Codex", "codex"], ["GitHub Copilot", "copilot"],
    ["Cursor", "cursor-agent"], ["Grok", "grok"], ["Antigravity", "agy"], ["Pi", "pi"], ["OMP", "omp"],
    ["Crush", "crush"], ["fx", "fx"], ["Kiro", "kiro-cli"], ["Amp", "amp"],
    ["OpenCode", "opencode"], ["Devin", "devin"],
]);

/** The tab strip lives in the parent document. Each guest owns its PTYs and renderer. */
export function enableTerminalSessions(bsd: boolean) {
    if (!bsd) document.documentElement.dataset.codingTools = JSON.stringify([...codingTools.keys()]);
    let vm: KernelHandle | null = null;
    const update = () => {
        const next = try$.get().vm;
        if (!next || next === vm) return;
        vm = next;
        document.documentElement.dataset.shellTabs = "ready";
        window.parent.dispatchEvent(new Event("sandbox-shell-availability"));
        void next.exited.then(() => {
            if (vm !== next) return;
            delete document.documentElement.dataset.shellTabs;
            window.parent.dispatchEvent(new Event("sandbox-shell-availability"));
        });
    };
    try$.subscribe(update);
    update();
    document.addEventListener("sandbox-open-shell", event => {
        const { element, signal, tool, sourcePid } = (event as CustomEvent<{
            element: HTMLElement; signal: AbortSignal; tool?: string; sourcePid?: string;
        }>).detail;
        const command = tool && !bsd ? codingTools.get(tool) : undefined;
        if (tool && !command) return;
        if (vm) void openShell(element, signal, vm, bsd, command, sourcePid);
    });
}

async function openShell(el: HTMLElement, signal: AbortSignal, vm: KernelHandle, bsd: boolean, command?: string, sourcePid?: string) {
    let session: Pty | undefined;
    let dispose: (() => void) | undefined;
    const close = () => {
        dispose?.();
        void session?.close().catch(() => {});
    };
    signal.addEventListener("abort", close, { once: true });
    try {
        el.textContent = "Opening terminal…";
        const core = await GhosttyCore.load();
        if (signal.aborted) { core.dispose(); return; }
        el.replaceChildren();
        setTermFont(el, 16);
        const input = (data: string | Uint8Array) => { void session?.write(data).catch(() => {}); };
        const term: WTerm = new WTerm(el, {
            ...TERM_OPTIONS, core, onData: input, onBinary: input,
            onResize(cols, rows) {
                const px = termPixels(el, term);
                session?.resize(cols, rows, px.x, px.y);
            },
        });
        dispose = bindTerminal(el, term, core);
        await term.init();
        await tryGuestReady(vm);
        if (signal.aborted) return;
        const options = { cols: term.cols, rows: term.rows, timeout: 120000, signal };
        if (command) {
            const cwd = 'if [ -n "$2" ]; then cd "/proc/$2/cwd" 2>/dev/null || cd "$HOME"; else cd "$HOME"; fi;';
            const launch = cwd + "\n" + (command === "cursor-agent" ? launchCursor : 'exec "$1"');
            const pid = sourcePid && /^\d+$/.test(sourcePid) ? sourcePid : "";
            session = await vm.spawn("/bin/sh", ["-c", launch, "coding-tool", command, pid], {
                ...options, env: { _kw_neofetch: "1" },
            });
        } else session = bsd ? await spawnLoginPty(vm.vsock!, options) : await vm.spawn(undefined, [], options);
        if (signal.aborted) { await session.close(); return; }
        el.dataset.shellPid = String(session.pid);
        const px = termPixels(el, term);
        session.resize(term.cols, term.rows, px.x, px.y);
        if (!el.closest("[inert]") && !window.frameElement?.closest("[inert]")) term.focus();
        await session.output.pipeTo(new WritableStream({ write: chunk => term.write(chunk) }), { signal });
        delete el.dataset.shellPid;
        if (!signal.aborted) term.write("\r\n[host] Shell exited. Close this tab or open another terminal.\r\n");
    } catch (error) {
        if (!signal.aborted) {
            close();
            dispose = undefined;
            el.textContent = "Terminal unavailable: " + String(error);
        }
    }
}
