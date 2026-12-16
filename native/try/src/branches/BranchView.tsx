// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useLayoutEffect, useRef, useState } from "react";
import type { GhosttyCore } from "@wterm/ghostty";
import { WTerm } from "@wterm/dom";
import { bindTerminal, setTermFont, TERM_OPTIONS } from "../sandbox/term.ts";

import { branchByLink } from "./branch-history.ts";
import { try$ } from "../gateway/session.ts";
import { tryOrigin } from "../gateway/registration.ts";
import { TryBar } from "../app/TryApp.tsx";
import { connectToolbar, type ToolbarState, type ToolbarActions } from "./branch-toolbar.ts";
import type { TryConfig } from "../app/config.ts";

import { channelName, type Chunk } from "./branch-console.ts";

export function BranchView({ link, cfg, bsd, boot, core }: { core: GhosttyCore; link: string; cfg: TryConfig; bsd?: string; boot: () => void }) {
    const ref = useRef<HTMLDivElement>(null);

    const [legacy, setLegacy] = useState(false);

    const [remote, setRemote] = useState<{ state: ToolbarState; actions: ToolbarActions }>();

    useLayoutEffect(() => {
        const connection = connectToolbar(link, (state) => {
            clearTimeout(timeout);
            setLegacy(false);
            setRemote({ state, actions: connection.actions });
        });
        const timeout = setTimeout(() => {
            const node = branchByLink(link);
            if (!node) return;
            const host = new URL(tryOrigin()).hostname;
            setLegacy(true);
            setRemote({
                state: {
                    view: {
                        ...try$.get(),
                        phase: "online",
                        name: node.name,
                        ssh: "ssh " + node.name + "@" + host,
                        host,
                        instance: node.id,
                        link,
                    },
                    herdrReady: true,
                },
                actions: connection.actions,
            });
        }, 1800);
        return () => {
            clearTimeout(timeout);
            connection.close();
        };
    }, [link]);

    useLayoutEffect(() => {
        const el = ref.current!;
        const channel = new BroadcastChannel(channelName(link));
        const view = crypto.randomUUID();
        let attached = false,
            disposed = false;

        const input = (text: Chunk) => channel.postMessage({ type: "input", view, text });

        setTermFont(el, 16);
        const term = new WTerm(el, { ...TERM_OPTIONS, core, onData: input, onBinary: input });
        const dispose = bindTerminal(el, term, core);
        let timer: ReturnType<typeof setTimeout>;

        const detach = () => channel.postMessage({ type: "detach", view });

        addEventListener("pagehide", detach);
        void term.init().then(() => {
            if (disposed) return;
            channel.onmessage = ({ data }) => {
                if (data.type === "history" && data.view === view && !attached) {
                    attached = true;
                    if (data.title) document.title = data.title;
                    clearTimeout(timer);
                    for (const chunk of data.history) term.write(chunk);
                    term.focus();
                } else if (data.type === "restarting") {
                    attached = false;
                    clearTimeout(timer);
                    term.write("\x1bcRestoring snapshot…\r\n");
                } else if (data.type === "available" && !attached) {
                    channel.postMessage({ type: "attach", view });
                } else if (data.type === "output" && attached) term.write(data.chunk);
                else if (data.type === "closed" && attached) boot();
            };
            channel.postMessage({ type: "attach", view });
            timer = setTimeout(boot, 1200);
        });
        return () => {
            disposed = true;
            clearTimeout(timer);
            removeEventListener("pagehide", detach);
            detach();
            channel.close();
            dispose();
        };
    }, [link, boot, core]);

    return (
        <main id="try">
            {remote ? (
                <TryBar cfg={cfg} bsd={bsd} remote={remote} legacy={legacy} />
            ) : (
                <div id="try-bar" role="status">
                    Connecting to sandbox…
                </div>
            )}
            <div id="try-terminal-pane">
                <div id="try-term" ref={ref} />
            </div>
        </main>
    );
}
