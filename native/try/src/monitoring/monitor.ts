// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// GET /v1/events?monitor={id}: the dashboard's monitor as a text/event-stream
// (js/workerd/dashboard.js monitor()): ": connected", then every 2.5 s an
// "event: monitor" whose data is { lines, time } (the sample's lines) or
// { error } while the guest cannot be sampled. A sample runs the sampler
// script (native/crates/api/src/monitor.sh, imported as text at build time)
// in the guest with "sample\n" on its stdin and takes what lies between
// UKMON_BEGIN and UKMON_END.
import MONITOR from "../../../crates/api/src/monitor.sh?raw";
import type { KernelHandle } from "../../../../js/core/instance.ts";
import type { Machine } from "../gateway/machine.ts";

const INTERVAL_MS = 2500;
const SAMPLE_TIMEOUT_MS = 60000;
const encoder = new TextEncoder();

const delay = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** One sample's lines, or null when the guest gave none. */
export async function sampleLinux(vm: KernelHandle, signal: AbortSignal): Promise<string[] | null> {
    const { stdout } = await vm.exec("/bin/sh", ["-c", MONITOR], {
        input: "sample\n",
        signal: AbortSignal.any([signal, AbortSignal.timeout(SAMPLE_TIMEOUT_MS)]),
        maxBuffer: 1 << 20,
        timeout: SAMPLE_TIMEOUT_MS,
    });
    const m = /UKMON_BEGIN\n([\s\S]*?)UKMON_END\n/.exec(stdout);
    return m ? m[1]!.trimEnd().split("\n") : null;
}

/** The event stream; it ends when `signal` aborts (the gateway dropped the request). */
export function monitorStream(box: Machine, signal: AbortSignal): ReadableStream<Uint8Array> {
    let next = 0;
    return new ReadableStream<Uint8Array>({
        start(controller) {
            controller.enqueue(encoder.encode(": connected\n\n"));
        },
        async pull(controller) {
            if (next > Date.now()) await delay(next - Date.now());
            if (signal.aborted) {
                controller.close();
                return;
            }
            let data: unknown;
            try {
                const lines = box.vm && !box.exited ? await sampleLinux(box.vm, signal) : null;
                if (!lines) throw new Error("incomplete sample");
                data = { lines, time: Date.now() };
            } catch {
                data = { error: "Waiting for guest monitor." };
            }
            if (signal.aborted) {
                controller.close();
                return;
            }
            controller.enqueue(encoder.encode(`event: monitor\ndata: ${JSON.stringify(data)}\n\n`));
            next = Date.now() + INTERVAL_MS;
        },
    });
}
