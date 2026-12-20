// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The boot: the little of web/src/boot.ts the Try page needs, on the SDK
// (../../js/core, ../../js/web) directly. Download and compile the kernel
// (its progress as host lines in the terminal), boot it with the image over
// HTTP Range from the CDN (config.ts), the sandbox's own data disk
// (kwdata-try-<16 hex of the link>, session.ts tryDataDiskName(); made from
// the bundle's template on first use), the Wisp network and the tailnet
// node from the enrollment (session.ts tryTailscaleSpec()), one CPU. Worker
// mode where the page is cross-origin isolated (the data disk in OPFS;
// disks and the network as specs the SDK's worker builds), else inline on
// the page's thread (IndexedDB; the disks opened here, as web/src/data.ts
// attachDataDisk() does). The console goes to the terminal (session.ts
// writeTryBootOutput()); attachTry() hands the kernel to the tab worker.
import {
    importingShare,
    branching,
    branchStarted,
    receiveBranch,
    rememberTerminal,
    seedBranchDisk,
} from "../branches/branch.ts";
import {
    BootError,
    decodeSnapshot,
    bundledBoot,
    loadKernelModule,
    type BlockDevice,
    type BootProgress,
    type CreateKernelOptions,
    type DiskSpec,
    type KernelHandle,
    type NetSpec,
} from "../../../../js/core/index.ts";
import { createKernelOn } from "../../../../js/core/create-kernel.ts";
import { openDataDisk, openDistroDisk } from "../../../../js/web/disk.ts";
import { DEFAULT_MEMORY_FALLBACK_MIB } from "../../../../js/web/memory.ts";
import { webPlatform } from "../../../../js/web/platform.ts";
import { bannerOnPty, type TryConfig } from "../app/config.ts";
import {
    attachTry,
    log,
    onTryTailscaleEvent,
    termSize,
    tryDataDiskName,
    tryTailscaleSpec,
    writeTryBootOutput,
} from "../gateway/session.ts";

import { BaseDisk, HttpBase } from "../../../../js/core/block.ts";
import { browserDiskFetch } from "../../../../js/web/range-cache.ts";

const encoder = new TextEncoder();
const DIM = "\x1b[90m",
    RED = "\x1b[31m",
    OK = "\x1b[32m",
    OFF = "\x1b[0m";
/** How long the boot waits for the sandbox link that names the data disk. */
const LINK_WAIT_MS = 30_000;

const fmtMiB = (n: number) => `${(n / 1048576).toFixed(1)} MiB`;

/** A host line in the terminal (and the browser console). */
export function host(m: string, tone: "dim" | "ok" | "err" = "dim"): void {
    log(`[host] ${m}`);
    writeTryBootOutput(encoder.encode(`${tone === "err" ? RED : tone === "ok" ? OK : DIM}[host] ${m}${OFF}\r\n`));
}

/** A Wisp server as the SDK wants it: an absolute ws(s) URL (KW_WISP may name a path on the page's origin). */
function wispUrl(s: string): string {
    const u = new URL(s, location.href);
    if (u.protocol === "http:") u.protocol = "ws:";
    else if (u.protocol === "https:") u.protocol = "wss:";
    return u.href;
}

/** The kernel module, its download shown as a line that updates in place. */
async function loadKernel(url: URL): Promise<WebAssembly.Module> {
    let shown = -1,
        line = false;
    const module = await loadKernelModule(url.href, {
        what: "kernel",
        fetch: { cache: "default" },
        onProgress: (p) => {
            const pct = p.total ? Math.floor((100 * p.loaded) / p.total) : -1;
            if (pct === shown && !p.done) return;
            shown = pct;
            const text = p.done
                ? `Downloaded the kernel (${fmtMiB(p.loaded)})`
                : `Downloading the kernel… ${pct >= 0 ? `${pct}%` : fmtMiB(p.loaded)}`;
            writeTryBootOutput(
                encoder.encode(
                    `${line ? "\r\x1b[2K" : ""}${p.done ? OK : DIM}[host] ${text}${OFF}${p.done ? "\r\n" : ""}`,
                ),
            );
            line = !p.done;
        },
    });
    if (line) writeTryBootOutput(encoder.encode("\r\n"));
    return module;
}

const distroFetch = (cfg: TryConfig) => ({
    sharedSources: cfg.distro.sharedSources,
    segmentedSize: cfg.distro.segmented ? cfg.distro.size : undefined,
    cacheRanges: true,
    parallelRanges: 4,
    chunkSize: cfg.mobile ? undefined : 1024 * 1024,
});

/** The guest starts a second login on hvc0. Its banner uses cursor motion,
 * so finish the serial boot log at the welcome line and let the visible
 * login PTY render its own Neofetch banner and prompt together. */
function serialBootLog(): (bytes: Uint8Array) => void {
    const encoder = new TextEncoder();
    const decoder = new TextDecoder();
    let partial = "",
        finished = false;
    return (bytes) => {
        if (finished) return;
        const text = partial + decoder.decode(bytes, { stream: true });
        const end = text.lastIndexOf("\n") + 1;
        partial = text.slice(end);
        const lines = text.slice(0, end);
        const welcome = /^Welcome to [^\n]* on unkernel [^\n]*\n/m.exec(lines);
        finished = !!welcome;
        if (lines)
            writeTryBootOutput(encoder.encode(welcome ? lines.slice(0, welcome.index + welcome[0].length) : lines));
    };
}

// Linux accepts concatenated initramfs archives, with a four-byte aligned newc header.
// The extra lower layer is present before the first serial login and never touches the data disk.
function appendInitrd(base: Uint8Array | undefined, archive: string) {
    if (!base) throw new Error("Repository launch requires the bundled initramfs.");
    const layer = atob(archive);
    const offset = Math.ceil(base.byteLength / 4) * 4;
    const combined = new Uint8Array(offset + layer.length);
    combined.set(base);
    for (let i = 0; i < layer.length; i++) combined[offset + i] = layer.charCodeAt(i);
    return combined;
}

function sandboxInitrd(cfg: TryConfig, initrd: Uint8Array | undefined) {
    if (cfg.layer) initrd = appendInitrd(initrd, __KW_PROFILE_INIT__);
    if (cfg.repository) initrd = appendInitrd(initrd, __KW_REPO_LAYER__);
    return initrd;
}

function workspaceDiskRequired(): boolean {
    const params = new URLSearchParams(location.search);
    return params.has("diskGiB") || params.get("profile") === "services" || params.get("services") === "clients" || params.has("dev") || params.has("runtime") || !!(window.frameElement as HTMLIFrameElement | null)?.dataset.serviceName;
}

/** Boot the sandbox's machine; resolves with the kernel once it runs (user space comes later: TryApp.tsx waits for the shell). */
export async function boot(cfg: TryConfig): Promise<KernelHandle> {
    if (cfg.distroWhy) host(cfg.distroWhy);
    host(
        `${cfg.distro.name} ${cfg.distro.imageId ? `(${cfg.distro.imageId}) ` : ""}from ${cfg.distro.url} (${fmtMiB(cfg.distro.size)}, read as needed)`,
    );
    const module = await loadKernel((cfg.cpus > 1 && cfg.kernelSmpUrl) || cfg.kernelUrl);
    host(
        `Compiled the kernel (Linux ${cfg.linux || "?"}); ${cfg.memMiB} MiB of memory (${cfg.memWhy}), ${cfg.jit ? "JIT on" : "JIT off (?jit=0)"}, ${cfg.cpus} requested vCPU${cfg.cpus === 1 ? "" : "s"}`,
        "ok",
    );
    const bundle = bundledBoot(module);
    // The sandbox's own disk, named by its link (the gateway's registration), never a shared one.
    const name =
        importingShare || branching || location.hash === "#view" || workspaceDiskRequired()
            ? await tryDataDiskName()
            : await Promise.race([
                  tryDataDiskName(),
                  new Promise<null>((r) => setTimeout(() => r(null), LINK_WAIT_MS)),
              ]);
    const branch = await receiveBranch("linux", cfg.layer?.url ?? cfg.distro.url);
    const restored = branch?.ram
        ? decodeSnapshot(
              new Uint8Array(await branch.ram.arrayBuffer()),
              importingShare ? cfg.memMiB * 1048576 : undefined,
          )
        : undefined;
    if (branch) {
        if ((!restored && !importingShare) || !name || (restored && restored.disks.length !== (cfg.layer ? 3 : 2)))
            throw new Error("Incomplete Linux checkpoint");
        await seedBranchDisk(name, branch.disk, cfg.worker, restored);
        rememberTerminal(branch.terminal);
    }
    if (!name && workspaceDiskRequired()) throw new Error("This sandbox requires its saved data disk.");
    if (!name)
        host(
            `no sandbox link from the gateway within ${LINK_WAIT_MS / 1000} s: no /data this boot, the root's changes stay in memory`,
            "err",
        );
    // The tailnet node, once enrolled (session.ts bounds the wait; without it the network is Wisp only).
    const tailscale = await tryTailscaleSpec();
    const net: NetSpec = {
        kind: "net",
        backend: { kind: "wisp", servers: cfg.wisp.map(wispUrl) },
        ...(tailscale ? { tailscale } : {}),
    };

    const onProgress = (p: BootProgress) => {
        if (p.stage === "memory")
            host(
                `${p.mib} MiB of memory${p.failures.length ? ` (${p.requestedMiB} MiB failed: ${p.failures.join("; ")})` : ""}`,
            );
        else if (p.stage === "start") host(`Starting Linux: ${p.cmdline}`);
    };

    let diskErrorReported = false;
    const common: CreateKernelOptions = {
        onDiskError(index, error) {
            if (diskErrorReported) return;
            diskErrorReported = true;
            const message = "Sandbox disk " + index + " could not save: " + String(error);
            log("[try] " + message);
            document.dispatchEvent(new CustomEvent("try-terminal-notice", { detail: "\r\n" + message + "\r\n" }));
        },
        ...(restored ? { restore: restored } : {}),
        kernel: module,
        ...((cfg.layer || cfg.repository) && !restored ? { initrd: sandboxInitrd(cfg, bundle.initrd) } : {}),
        ...(bundle.cmdline ? { cmdline: bundle.cmdline } : {}),
        memoryMiB: cfg.memMiB,
        memoryFallbackMiB: [...DEFAULT_MEMORY_FALLBACK_MIB],
        jit: cfg.jit,
        cpus: cfg.cpus,
        consoleSize: { cols: termSize.cols, rows: termSize.rows },
        onOutput: bannerOnPty(cfg.distro) ? serialBootLog() : writeTryBootOutput,
        log,
        onProgress,
        vsock: true, // the terminals and the tab worker's API (kwtty sessions)
        onTailscale: onTryTailscaleEvent,
    };
    const platform = webPlatform(cfg.kernelUrl);
    let vm: KernelHandle;
    if (cfg.worker) {
        // The worker builds the disks and the network from specs; the data disk in OPFS (several times faster than IndexedDB).
        const disks: DiskSpec[] = name
            ? [
                  {
                      kind: "data",
                      template: "bundled",
                      mode: "persistent",
                      backend: "opfs",
                      name,
                      size: cfg.dataSizeGiB * 1073741824,
                      requirePersistent: !!branch || workspaceDiskRequired(),
                      optional: !branch && location.hash !== "#view" && !workspaceDiskRequired(),
                  },
              ]
            : [];
        if (cfg.layer) disks.push({kind: "http", url: cfg.layer.url, readOnly: true, cacheRanges: true, segmentedSize: cfg.layer.size});
        try {
            vm = await createKernelOn(platform, {
                ...common,
                worker: true,
                kernelFetch: { cache: "default" },
                disks,
                distro: { kind: "http", url: new URL(cfg.distro.url, location.href).href, ...distroFetch(cfg) },
                net,
            });
        } catch (e) {
            if (branch || !(e instanceof BootError && e.stage === "support")) throw e;
            host(`the kernel worker could not start (${e.message}); booting on the page's thread`);
            const up = cfg.cpus > 1 ? await loadKernel(cfg.kernelUrl) : module;
            const upBundle = bundledBoot(up);
            vm = await bootInline(
                cfg,
                platform,
                { ...common, kernel: up, cpus: 1, cmdline: upBundle.cmdline,
                    ...((cfg.layer || cfg.repository) && !restored ? { initrd: sandboxInitrd(cfg, upBundle.initrd) } : {}) },
                upBundle.datadisk,
                name,
                net,
            );
        }
    } else vm = await bootInline(cfg, platform, common, bundle.datadisk, name, net);
    branchStarted();
    attachTry(vm);
    void vm.exited.then((r) => host(`the machine stopped: ${r.reason || `code ${r.code}`}`, "err"));
    return vm;
}

/** Inline: the data disk in IndexedDB (a copy of the template in memory where it cannot be kept), the image opened here. */
async function bootInline(
    cfg: TryConfig,
    platform: ReturnType<typeof webPlatform>,
    common: CreateKernelOptions,
    template: Uint8Array | undefined,
    name: string | null,
    net: NetSpec,
): Promise<KernelHandle> {
    const disks: BlockDevice[] = [];
    if (!template && workspaceDiskRequired()) throw new Error("This sandbox requires a writable data disk template.");
    if (name && !template) host("the kernel has no data disk template: no /data this boot", "err");
    else if (name && template) {
        const size = cfg.dataSizeGiB * 1073741824;
        try {
            disks.push(
                await openDataDisk({
                    template,
                    name,
                    size,
                    log,
                    onError: (e) => host(`data disk: ${(e as Error)?.message ?? e}`, "err"),
                }),
            );
        } catch (e) {
            if (importingShare || location.hash === "#view" || workspaceDiskRequired()) throw e;
            // A saved disk of another format, or IndexedDB refusing (private browsing): a copy of the template, in memory (web/src/data.ts).
            host(
                `data disk: not kept (${(e as Error).name}: ${(e as Error).message}); this tab's /data is a fresh disk in memory`,
                "err",
            );
            disks.push(await openDataDisk({ template, name, size, mode: "snapshot", snapshotLimit: 0, log }));
        }
    }
    if (cfg.layer) disks.push(new BaseDisk(await HttpBase.open(cfg.layer.url, {
        strict: true, fetch: browserDiskFetch(cfg.layer.url, true, cfg.layer.size),
    })));
    const distro = await openDistroDisk(cfg.distro.url, { log, ...distroFetch(cfg), sha256: cfg.distro.sha256 });
    return createKernelOn(platform, { ...common, disks, distro, net });
}
