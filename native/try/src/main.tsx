// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Entry: read the URL (config.ts), render the page (TryApp.tsx), register
// with the gateway and open the tunnel (session.ts startTry()) while the
// browser is checked (the SDK's checkSupport(): JSPI) and the kernel boots
// (boot.ts). A browser without JSPI gets the reason in the terminal.
import "@wterm/dom/src/terminal.css";
import { GhosttyCore } from "@wterm/ghostty";
import "./app/style.css";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { WorkerKernel } from "../../../js/core/worker-host.ts";
import { KernelInstance } from "../../../js/core/instance.ts";
import { checkSupport } from "../../../js/core/index.ts";
import { enableTerminalSessions } from "./sandbox/terminal-sessions.ts";
import { boot, host } from "./sandbox/boot.ts";
import { deletedBranch } from "./branches/branch-history.ts";
import { deleteBranch, removeSandboxDisk } from "./branches/delete-branch.ts";
import { BranchView } from "./branches/BranchView.tsx";
import { LINK_RE } from "./gateway/registration.ts";
import { runtimeChoices } from "./environments/runtime.ts";
import { readConfig } from "./app/config.ts";
import { dataDiskNameFor, detachTry, startTry, try$ } from "./gateway/session.ts";
import { SandboxResources, type Resources } from "./app/SandboxResources.tsx";
import { RepositoryPicker } from "./app/RepositoryPicker.tsx";
import { TryApp } from "./app/TryApp.tsx";

import { SharedLanding } from "./branches/Share.tsx";
import { resettingConsole } from "./branches/branch-console.ts";
import { activeSlot, beginSlot, RestartFromSnapshot, slotKey } from "./branches/local-snapshot.ts";
import { importShare, type Branch } from "./branches/branch.ts";
// Rendered at once, so the terminal exists before the first host line.
const root = createRoot(document.getElementById("root")!);

if (window === window.top) {
    const picker = document.createElement("div");
    document.body.append(picker);
    createRoot(picker).render(<><RepositoryPicker /><SandboxResources /></>);
}

function requestedBsd() {
    const name = new URLSearchParams(location.search).get("distro");
    return name === "freebsd" || name === "openbsd" || name === "netbsd" ? name : null;
}

async function loadTerminalCore() {
    try {
        return await GhosttyCore.load();
    } catch (error) {
        root.render(
            <main role="alert">
                Could not load the terminal engine. {String(error)}{" "}
                <button onClick={() => location.reload()}>Retry</button>
            </main>,
        );
        return null;
    }
}

let installedTerminalActions = false;
let rollingBack = false;
async function rollback(link: string, state: Branch) {
    const vm = try$.get().vm;
    if (!vm || try$.get().link !== link || rollingBack) throw new Error("Sandbox is unavailable for restore.");
    rollingBack = true;
    try {
        const distro = requestedBsd() ?? readConfig().distro.name;
        const previousSlot = activeSlot(link);
        const next = previousSlot === "-a" ? "b" : "a";
        // Check storage access before stopping the guest. Keep its current disk
        // selected on reload until the replacement kernel successfully attaches.
        localStorage.setItem(slotKey(link), previousSlot.slice(1));
        await removeSandboxDisk(dataDiskNameFor(link) + "-" + next, distro);
        resettingConsole(true);
        await vm.stop();
        window.parent.document.dispatchEvent(new CustomEvent("sandbox-reset-terminals", { detail: document }));
        flushSync(() => root.render(null));
        detachTry();
        beginSlot(link, next);
        importShare(state);
        await openSandbox(state);
    } finally {
        resettingConsole(false);
        rollingBack = false;
    }
}

document.addEventListener("try-edit-resources", event => {
    const { vm, link } = try$.get();
    if (!vm || !link || rollingBack) return;
    const cfg = readConfig();
    const bsd = requestedBsd();
    const os = bsd ?? cfg.distro.name;
    const disk = vm instanceof WorkerKernel ? vm.disks.find(d => d.index === 0)
        : vm instanceof KernelInstance ? vm.kernel.block.disks[bsd ? 0 : 1] : undefined;
    const current: Resources = {cpus: vm.stats().cpus, mem: vm.memoryMiB, diskGiB: disk ? disk.size / 1073741824 : cfg.dataSizeGiB};
    async function apply(values: Resources) {
        if (!vm || !link || vm !== try$.get().vm || rollingBack) throw Error("Reopen the editor for the current sandbox.");
        if (values.cpus === current.cpus && values.mem === current.mem && values.diskGiB === current.diskGiB) return;
        rollingBack = true;
        try {
            if (!disk?.persistent) throw Error("A saved writable disk is required before restarting.");
            if (bsd) await (await import("./sandbox/bsdHerdr.ts")).syncBsd(vm);
            else {
                if (!(await vm.sync({timeout: 30000}))) throw Error("Disk sync timed out. Your sandbox is still running.");
            }
            const url = new URL(location.href);
            for (const [key, value] of Object.entries(values)) url.searchParams.set(key, String(value));
            localStorage.setItem("try.resources." + link, JSON.stringify(values));
            history.replaceState(history.state, "", url);
            resettingConsole(true);
            await vm.stop();
            window.parent.document.dispatchEvent(new CustomEvent("sandbox-reset-terminals", {detail: document}));
            flushSync(() => root.render(null));
            detachTry();
            try {
                await openSandbox(undefined, true);
            } catch (error) {
                if (!bsd) throw error;
                // A failed offline grow leaves the saved disk available. Resume
                // with the previous settings instead of retrying it on every visit.
                const previous = new URL(location.href);
                for (const [key, value] of Object.entries(current)) previous.searchParams.set(key, String(value));
                localStorage.setItem("try.resources." + link, JSON.stringify(current));
                history.replaceState(history.state, "", previous);
                flushSync(() => root.render(null));
                await openSandbox(undefined, true);
                throw Error("Reopened the sandbox after the resource update failed. " + String(error));
            }
        } finally {
            resettingConsole(false);
            rollingBack = false;
        }
    }
    window.parent.document.dispatchEvent(new CustomEvent("try-customize-resources", {
        detail: {titles: (event as CustomEvent).detail.titles, catalog: {[os]: {size: disk?.size ?? 0}}, os, worker: cfg.worker, current, apply},
    }));
});

async function openSandbox(state?: Branch, resizing = false) {
    const cfg = readConfig();
    if (state?.ram) {
        cfg.cpus = state.cpus ?? cfg.cpus;
        cfg.memMiB = state.mem ?? cfg.memMiB;
    }
    const bsdName = requestedBsd();
    const bsd = bsdName ? await import("./app/BsdTryApp.tsx") : undefined;
    const unavailable = bsdName ? null : cfg.distroWhy;
    const core = unavailable ? null : await loadTerminalCore();
    if (!unavailable && !core) {
        if (state || resizing) throw new Error("Could not reopen the terminal engine.");
        return;
    }
    const bsdBoot = bsd && (state || resizing) ? Promise.withResolvers<void>() : undefined;
    flushSync(() =>
        root.render(
            <RestartFromSnapshot.Provider value={rollback}>
                {unavailable ? (
                    <main id="try">
                        <div id="try-bar" role="status">
                            {unavailable}
                        </div>
                    </main>
                ) : bsd && bsdName ? (
                    <bsd.BsdTryApp name={bsdName} cfg={cfg} core={core!} bootResult={bsdBoot} />
                ) : (
                    <TryApp cfg={cfg} core={core!} />
                )}
            </RestartFromSnapshot.Provider>,
        ),
    );

    if (!unavailable && !installedTerminalActions) {
        installedTerminalActions = true;
        enableTerminalSessions(Boolean(bsdName));
    }

    if (bsdBoot) await bsdBoot.promise;
    if (bsdName || unavailable) return;
    startTry(cfg);
    const support = await checkSupport();
    if (!support.wasm || !support.bigint || !support.jspi) {
        host(
            `this browser cannot run the sandbox: ${support.problems.join("; ")}. Use a current Chrome, Edge or Firefox.`,
            "err",
        );
        return;
    }
    try {
        await boot(cfg);
    } catch (error) {
        host(`the boot failed: ${(error as Error).message ?? error}`, "err");
        console.error(error);
        if (state || resizing) throw error;
    }
}
document.documentElement.dataset.runtimeChoices = JSON.stringify(runtimeChoices);
const params = new URLSearchParams(location.search);
const link = params.get("id");
const removed = deletedBranch(link);
const share = location.hash.match(/^#share=([a-f0-9]{64})$/)?.[1];
if (share) {
    root.render(
        <SharedLanding
            id={share}
            start={async (m, state) => {
                const url = new URL(location.pathname, location.origin);
                url.searchParams.set("distro", m.distro);
                for (const key of ["dev", "runtime", "version", "jdk", "otp", "profile", "diskGiB", "cpus", "mem"]) {
                    const value = params.get(key);
                    if (value) url.searchParams.set(key, value);
                }
                url.searchParams.set("layers", params.get("layers") === "1" ? "1" : "0");
                url.searchParams.set("shared-copy", "1");
                if (m.ram) {
                    url.searchParams.set("cpus", String(m.cpus));
                    url.searchParams.set("mem", String(m.mem));
                }
                if (m.system === "linux") {
                    const target = readConfig(url.search);
                    if (target.distroWhy || (target.layer?.url ?? target.distro.url) !== m.image)
                        throw new Error("This snapshot's base image is unavailable.");
                    if (m.ram && target.cpus !== m.cpus)
                        throw new Error("This browser cannot resume the snapshot's CPU configuration.");
                }
                importShare(state);
                history.replaceState(null, "", url);
                await openSandbox();
            }}
        />,
    );
} else if (removed) {
    const done = () =>
        root.render(
            <main id="try">
                <div id="try-bar" role="status">
                    Branch {removed.name} deleted.
                </div>
            </main>,
        );

    const clean = () => {
        root.render(
            <main id="try">
                <div id="try-bar" role="status">
                    Deleting {removed.name}…
                </div>
            </main>,
        );
        void deleteBranch(removed, true).then(done, (error) =>
            root.render(
                <main id="try">
                    <div id="try-bar" role="alert">
                        {String(error)} <button onClick={clean}>Retry deletion</button>
                    </div>
                </main>,
            ),
        );
    };

    if (removed.deletion === "done") done();
    else clean();
} else {
    // A new sandbox receives its id after registration, so read the current URL.
    window.addEventListener("storage", (event) => {
        if (event.key?.startsWith("kw.try.lineage.") && deletedBranch(new URLSearchParams(location.search).get("id")))
            location.reload();
    });
    if (location.hash === "#view" && link && LINK_RE.test(link) && typeof BroadcastChannel !== "undefined") {
        void loadTerminalCore().then((core) => {
            if (core)
                root.render(
                    <BranchView
                        core={core}
                        link={link}
                        cfg={readConfig()}
                        bsd={requestedBsd() ?? undefined}
                        boot={openSandbox}
                    />,
                );
        });
    } else openSandbox();
}
