// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { KernelHandle } from "../../../../js/core/index.ts";
import { services } from "./catalog.ts";

const frame = (window.frameElement as HTMLIFrameElement | null)?.dataset;
export const tabService = services.find(service => service.name === frame?.serviceName);
let finish: (() => void) | undefined;

// Print first-start output before handing the primary terminal to login.
// Service readiness uses the guest command channel independently of the shell.
export const initialServiceStart = tabService && frame?.startPending
    ? new Promise<void>(resolve => { finish = resolve; })
    : Promise.resolve();

export function finishServiceStart() {
    finish?.();
    finish = undefined;
}

let follower: AbortController | undefined;

export function serviceLogInput(data: string | Uint8Array): boolean {
    if (!follower) return false;
    if (typeof data === "string" ? data === "\x03" : data.length === 1 && data[0] === 3) follower.abort();
    return true;
}

export function stopFollowingLogs() {
    const active = follower && !follower.signal.aborted;
    follower?.abort();
    return Boolean(active);
}

export function followServiceLogs(vm: KernelHandle, container: string, write: (text: string) => void, bundled = false) {
    if (follower && !follower.signal.aborted) return;
    const controller = new AbortController();
    follower = controller;
    write("\r\nFollowing service logs. Press Ctrl+C to return to the shell.\r\n");
    void (async () => {
        // Only the log reader is attached. Closing the reader leaves the service running.
        const proc = await vm.spawn("/bin/sh", ["-c", bundled ? 'exec tail -n 20 -f "/run/unkernel-services/$1.log"' : 'exec /usr/bin/docker logs --follow --tail 20 "$1" 2>&1', "logs", container],
            { user: "root", pty: false });
        const detach = () => { void proc.close().catch(() => {}); };
        controller.signal.addEventListener("abort", detach, { once: true });
        try {
            if (controller.signal.aborted) { detach(); return; }
            await proc.stdin.close();
            const decoder = new TextDecoder();
            const reader = proc.stdout.getReader();
            void proc.stderr.cancel().catch(() => {});
            try {
                for (;;) {
                    const { value, done } = await reader.read();
                    if (done || controller.signal.aborted) break;
                    write(decoder.decode(value, { stream: true }).replace(/[^\t\n\x20-\x7e\u00a0-\uffff]/g, "").replaceAll("\n", "\r\n"));
                }
            } finally { reader.releaseLock(); }
        } finally {
            controller.signal.removeEventListener("abort", detach);
            await proc.close().catch(() => {});
        }
    })().catch(error => {
        if (!controller.signal.aborted) write("\r\nCould not follow container logs: " + String(error) + "\r\n");
    }).finally(() => {
        if (follower !== controller) return;
        follower = undefined;
        write("\r\nService log stream closed.\r\n");
        finishServiceStart();
    });
}
