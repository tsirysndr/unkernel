// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export type Chunk = string | Uint8Array;

export const channelName = (link: string) => "kw.try.console." + link;
let resetting = false;
export function resettingConsole(value: boolean) { resetting = value; }
const historyLimit = 256 * 1024;

/** A second tab shares the running shell without mounting its disk twice. */
export function publishConsole(input: (data: Chunk) => void) {
    let channel: BroadcastChannel | undefined;
    let history: Chunk[] = [],
        bytes = 0;
    const views = new Set<string>();

    function close() {
        channel?.postMessage({ type: resetting ? "restarting" : "closed" });
        channel?.close();
        channel = undefined;
        views.clear();
    }

    addEventListener("pagehide", close);
    return {
        register(link: string) {
            if (channel || !link) return;
            if (typeof BroadcastChannel === "undefined") return;
            channel = new BroadcastChannel(channelName(link));
            channel.postMessage({ type: "available" });
            channel.onmessage = ({ data }) => {
                if (data.type === "attach") {
                    views.add(data.view);
                    channel?.postMessage({ type: "history", view: data.view, history, title: document.title });
                } else if (data.type === "detach") views.delete(data.view);
                else if (
                    data.type === "input" &&
                    views.has(data.view) &&
                    (typeof data.text === "string" || data.text instanceof Uint8Array)
                )
                    input(data.text);
            };
        },
        write(chunk: Chunk) {
            history.push(chunk);
            bytes += chunk.length;
            while (bytes > historyLimit && history.length > 1) bytes -= history.shift()!.length;
            if (views.size) channel?.postMessage({ type: "output", chunk });
        },
        close() {
            close();
            removeEventListener("pagehide", close);
            history = [];
        },
    };
}
