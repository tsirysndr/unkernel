// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import "@wterm/dom/src/terminal.css";
import { publishConsole } from "../branches/branch-console.ts";
import type { GhosttyCore } from "@wterm/ghostty";
import { WTerm } from "@wterm/dom";
import { useLayoutEffect, useRef, useState } from "react";
import { branchStarted, receiveBranch } from "../branches/branch.ts";
import { createKernelOn } from "../../../../js/core/create-kernel.ts";
import { type KernelHandle } from "../../../../js/core/instance.ts";
import { webPlatform } from "../../../../js/web/platform.ts";
import type { TryConfig } from "./config.ts";
import { bindTerminal, setTermFont, TERM_OPTIONS } from "../sandbox/term.ts";

import { prepareBsdDisk } from "../sandbox/bsd-resize.ts";
import { warmHerdr } from "../sandbox/bsdHerdr.ts";
import { TryBar } from "./TryApp.tsx";
import {
    try$,
    startTry,
    attachTry,
    tryDataDiskName,
    tryTailscaleSpec,
    onTryTailscaleEvent,
} from "../gateway/session.ts";

const guests = {
    freebsd: { label: "FreeBSD", cmdline: "vfs.root.mountfrom=ufs:/dev/kwblk0" },
    openbsd: { label: "OpenBSD", cmdline: "" },
    netbsd: { label: "NetBSD", cmdline: "root=ld0a" },
};

type BsdGuest = keyof typeof guests;

interface ConsoleImage {
    kernel: string;
    kernelSmp?: string;
    disk: string;
    size: number;
    segmented?: boolean;
}

async function consoleImage(name: BsdGuest, signal: AbortSignal): Promise<ConsoleImage> {
    const response = await fetch(import.meta.env.BASE_URL + "guests.json", { signal, cache: "no-cache" });
    if (response.ok) {
        const entries = (await response.json()) as Partial<Record<BsdGuest, ConsoleImage>>;
        const image = entries[name];
        if (typeof image?.kernel === "string" && typeof image.disk === "string") return image;
    }
    throw new Error(guests[name].label + " is unavailable in this release.");
}

export function BsdTryApp({ name, cfg, core, bootResult }: { name: BsdGuest; cfg: TryConfig; core: GhosttyCore; bootResult?: PromiseWithResolvers<void> }) {
    const terminal = useRef<HTMLDivElement>(null);

    const guest = guests[name];

    const [imageUrl, setImageUrl] = useState<string>();

    const [diskImage, setDiskImage] = useState<{ url: string; size: number }>();

    const [herdrReady, setHerdrReady] = useState(false);

    useLayoutEffect(() => {
        const el = terminal.current!;
        const lifetime = new AbortController();
        let vm: KernelHandle | undefined;
        const mirror = publishConsole((data) => vm?.write(data));
        setTermFont(el, 16);
        const term = new WTerm(el, {
            ...TERM_OPTIONS, core,
            onData: (data) => vm?.write(data),
            onBinary: (data) => vm?.write(data),
            onResize: (cols, rows) => vm?.resize(cols, rows),
        });
        const dispose = bindTerminal(el, term, core);
        void (async () => {
            await term.init();
            if (lifetime.signal.aborted) return;
            term.write("[host] Opening the " + guest.label + " console…\r\n");
            if (!cfg.coarse) term.focus();
            const { kernel, kernelSmp, disk, segmented, size } = await consoleImage(name, lifetime.signal);
            if (lifetime.signal.aborted) return;
            setImageUrl(disk);
            if (segmented) setDiskImage({ url: disk, size });
            const cpus = cfg.cpus;
            startTry(cfg, { system: name, memoryMiB: cfg.memMiB, diskBytes: size });
            const servers = cfg.wisp.map((server) => {
                const url = new URL(server, location.href);
                if (url.protocol === "https:") url.protocol = "wss:";
                else if (url.protocol === "http:") url.protocol = "ws:";
                return url.href;
            });
            const branch = await receiveBranch(name, disk);
            const diskName = await tryDataDiskName();
            if (branch && !diskName) throw new Error("A new persistent disk is required to restore this copy");
            const persist = diskName + "-" + name;
            const resized = await prepareBsdDisk(name, {kernel, disk, size, segmented}, persist,
                (cfg.bsdDiskGiB ?? 0) * 1073741824, branch?.disk, guest.cmdline, cfg.worker, lifetime.signal,
                () => term.write("[host] Growing the BSD filesystem on a temporary disk copy…\r\n"));
            startTry(cfg, {system: name, memoryMiB: cfg.memMiB, diskBytes: resized.capacity});
            mirror.register(try$.get().link);
            const tailscale = await tryTailscaleSpec();
            const selectedKernel = cpus > 1 && kernelSmp ? new URL(kernelSmp, new URL(import.meta.env.BASE_URL, location.href)).href : kernel;
            vm = await createKernelOn(webPlatform(new URL(selectedKernel)), {
                worker: cfg.worker,
                cpus,
                jit: cfg.jit,
                kernel: selectedKernel,
                initrd: null,
                cmdline: guest.cmdline,
                memoryMiB: cfg.memMiB,
                disks: [
                    {
                        kind: "http",
                        url: disk,
                        persist,
                        writeThrough: true,
                        onMismatch: "refuse",
                        capacity: resized.capacity,
                        overlay: resized.overlay,
                        segmentedSize: segmented ? size : undefined,
                        cacheRanges: true,
                        parallelRanges: 4,
                    },
                ],
                vsock: true,
                net: {
                    kind: "net",
                    backend: { kind: "wisp", servers },
                    ...(tailscale && { tailscale: { ...tailscale, guestAddress: false } }),
                },
                onTailscale: onTryTailscaleEvent,
                consoleSize: { cols: term.cols, rows: term.rows },
                onOutput: (bytes) => {
                    mirror.write(bytes);
                    term.write(bytes);
                },
                signal: lifetime.signal,
            });
            branchStarted();
            attachTry(vm);
            bootResult?.resolve();
            void warmHerdr(vm, lifetime.signal)?.then(
                () => {
                    if (!lifetime.signal.aborted) setHerdrReady(true);
                },
                () => {
                    if (!lifetime.signal.aborted) setHerdrReady(true);
                },
            );
            vm.resize(term.cols, term.rows);
            await vm.exited;
            if (!lifetime.signal.aborted)
                term.write("\r\n[host] The guest stopped. Reload to start a new console.\r\n");
        })().catch((error: unknown) => {
            bootResult?.reject(error);
            if (!lifetime.signal.aborted) term.write("\r\n[host] " + String(error) + "\r\n");
        });
        return () => {
            mirror.close();
            lifetime.abort();
            dispose();
        };
    }, [cfg, guest, name, core, bootResult]);

    return (
        <div id="try">
            <TryBar cfg={cfg} bsd={name} bsdImage={imageUrl} diskImage={diskImage} herdrReady={herdrReady} />
            <div id="try-terminal-pane">
                <div id="try-term" ref={terminal} />
            </div>
        </div>
    );
}
