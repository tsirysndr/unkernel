// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { TryView } from "../gateway/session.ts";
import type { Branch } from "./branch.ts";
import type { CacheImage } from "../../../../js/web/image-cache.ts";
import type { Subscribe } from "../../../ui/src/machines/monitor/MonitorDialog.tsx";

export interface ToolbarState {
    view: Omit<TryView, "vm">;
    cpus?: number;
    image?: string;
    diskImage?: CacheImage;
    herdrReady: boolean;
    publicSnapshots?: boolean;
}

export interface ToolbarActions {
    restoreSnapshot(): Promise<void>;
    capture(programs?: boolean, publishing?: boolean): Promise<Branch>;
    subscribe: Subscribe;
}

const address = (link: string) => "kw.try.toolbar." + link;

export function serveToolbar(link: string, state: () => ToolbarState, actions: ToolbarActions) {
    const channel = new BroadcastChannel(address(link));
    const monitors = new Map<string, () => void>();

    const publish = () => channel.postMessage({ type: "state", state: state() });

    let closed = false;
    channel.onmessage = async ({ data }) => {
        if (data.type === "hello") {
            publish();
            return;
        }
        const id = data.id;
        if (typeof id !== "string") return;

        const reply = (type: string, value: unknown) => {
            if (!closed) channel.postMessage({ type, id, value });
        };

        if (data.type === "capture" || data.type === "restore-snapshot") {
            const result = new BroadcastChannel(address(link) + "." + id);
            try {
                const state =
                    data.type === "capture"
                        ? await actions.capture(data.programs, data.publishing)
                        : await actions.restoreSnapshot();
                result.postMessage({ state });
            } catch (error) {
                result.postMessage({ error: String(error) });
            } finally {
                result.close();
            }
        } else if (data.type === "monitor" && !monitors.has(id)) {
            monitors.set(
                id,
                actions.subscribe(
                    (sample) => reply("sample", sample),
                    (error) => reply("error", error),
                ),
            );
        } else if (data.type === "stop") {
            monitors.get(id)?.();
            monitors.delete(id);
        }
    };
    publish();
    return {
        publish,
        close() {
            closed = true;
            for (const stop of monitors.values()) stop();
            channel.close();
        },
    };
}

export function connectToolbar(link: string, update: (state: ToolbarState) => void) {
    const channel = new BroadcastChannel(address(link));
    const cancel = new Set<() => void>();
    channel.onmessage = ({ data }) => {
        if (data.type === "state") update(data.state);
    };
    channel.postMessage({ type: "hello" });
    function request<T>(type: "capture" | "restore-snapshot", programs?: boolean, publishing?: boolean) {
        return new Promise<T>((resolve, reject) => {
            const id = crypto.randomUUID();
            const result = new BroadcastChannel(address(link) + "." + id);

            function cleanup() {
                clearTimeout(timer);
                result.close();
                cancel.delete(stop);
            }

            function stop() {
                cleanup();
                reject(new Error("The branch checkpoint connection ended"));
            }

            const timer = setTimeout(stop, 220000);
            cancel.add(stop);
            result.onmessage = ({ data }) => {
                cleanup();
                if (data.error) reject(new Error(data.error));
                else resolve(data.state);
            };
            channel.postMessage({ type, id, programs, publishing });
        });
    }
    const actions: ToolbarActions = {
        capture: (programs, publishing) => request<Branch>("capture", programs, publishing),
        restoreSnapshot: () => request<void>("restore-snapshot"),
        subscribe(update, fail) {
            const id = crypto.randomUUID();

            function receive({ data }: MessageEvent) {
                if (data.id !== id) return;
                if (data.type === "sample") update(data.value);
                else if (data.type === "error") fail(data.value);
            }

            function stop() {
                if (!cancel.delete(stop)) return;
                channel.postMessage({ type: "stop", id });
                channel.removeEventListener("message", receive);
            }

            channel.addEventListener("message", receive);
            cancel.add(stop);
            channel.postMessage({ type: "monitor", id });
            return stop;
        },
    };

    function close() {
        for (const stop of cancel) stop();
        channel.close();
        removeEventListener("pagehide", close);
    }

    addEventListener("pagehide", close);
    return { actions, close };
}
