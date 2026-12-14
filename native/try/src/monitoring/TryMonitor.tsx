// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { createPortal } from "react-dom";
import type { KernelHandle } from "../../../../js/core/instance.ts";
import { MonitorDialog, type Subscribe } from "../../../ui/src/machines/monitor/MonitorDialog.tsx";
import { sample } from "../../../ui/src/machines/monitor/model.ts";
import script from "../../../crates/api/src/monitor.sh?raw";
import { sampleLinux } from "./monitor.ts";

export function subscribeMonitor(vm: KernelHandle, bsd?: string): Subscribe {
    return (update, fail) => {
        const controller = new AbortController();
        const signal = controller.signal;
        let timer: ReturnType<typeof setTimeout> | undefined;
        let prev: ReturnType<typeof sample> | undefined;
        void (async () => {
            try {
                const read = bsd
                    ? await (await import("../sandbox/bsdHerdr.ts")).bsdSampler(vm, signal, script)
                    : () => sampleLinux(vm, signal);

                const tick = async () => {
                    if (signal.aborted) return;
                    const lines = await read();
                    if (signal.aborted) return;
                    if (!lines) throw new Error("Incomplete guest measurements");
                    prev = sample(lines, Date.now(), prev);
                    update(prev);
                    timer = setTimeout(() => void tick().catch(onError), 2500);
                };

                await tick();
            } catch (error) {
                onError(error);
            }
        })();

        function onError(error: unknown) {
            if (!signal.aborted) {
                fail(String(error));
                controller.abort();
            }
        }

        return () => {
            clearTimeout(timer);
            controller.abort();
        };
    };
}

export default function TryMonitor({
    subscribe,
    cpus,
    name,
    id,
    bsd,
    close,
}: {
    subscribe: Subscribe;
    cpus?: number;
    name: string;
    id: string;
    bsd?: string;
    close: () => void;
}) {
    return createPortal(
        <MonitorDialog
            machine={{ id, name, metadata: { os: bsd ?? "Linux", cpus } }}
            close={close}
            subscribe={subscribe}
        />,
        document.body,
    );
}
