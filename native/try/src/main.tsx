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
import { checkSupport } from "../../../js/core/index.ts";
import { enableTerminalSessions } from "./sandbox/terminal-sessions.ts";
import { boot, host } from "./sandbox/boot.ts";
import { deletedBranch } from "./branches/branch-history.ts";
import { deleteBranch } from "./branches/delete-branch.ts";
import { BranchView } from "./branches/BranchView.tsx";
import { LINK_RE } from "./gateway/registration.ts";
import { readConfig } from "./app/config.ts";
import { startTry } from "./gateway/session.ts";
import { TryApp } from "./app/TryApp.tsx";

import { SharedLanding } from "./branches/Share.tsx";
import { importShare } from "./branches/branch.ts";
// Rendered at once, so the terminal exists before the first host line.
const root = createRoot(document.getElementById("root")!);

function requestedBsd() {
    const name = new URLSearchParams(location.search).get("distro");
    return name === "freebsd" || name === "openbsd" || name === "netbsd" ? name : null;
}

async function loadTerminalCore() {
    try {
        return await GhosttyCore.load();
    } catch (error) {
        root.render(<main role="alert">Could not load the terminal engine. {String(error)} <button onClick={() => location.reload()}>Retry</button></main>);
        return null;
    }
}

async function openSandbox() {
    const cfg = readConfig();
    const bsdName = requestedBsd();
    const bsd = bsdName ? await import("./app/BsdTryApp.tsx") : undefined;
    const unavailable = bsdName ? null : cfg.distroWhy;
    const core = unavailable ? null : await loadTerminalCore();
    if (!unavailable && !core) return;
    flushSync(() =>
        root.render(
            unavailable ? (
                <main id="try">
                    <div id="try-bar" role="status">
                        {unavailable}
                    </div>
                </main>
            ) : bsd && bsdName ? (
                <bsd.BsdTryApp name={bsdName} cfg={cfg} core={core!} />
            ) : (
                <TryApp cfg={cfg} core={core!} />
            ),
        ),
    );

    if (!unavailable) enableTerminalSessions(Boolean(bsdName));

    if (!bsdName && !unavailable)
        void (async () => {
            startTry(cfg);
            const s = await checkSupport();
            if (!s.wasm || !s.bigint || !s.jspi) {
                host(
                    `this browser cannot run the sandbox: ${s.problems.join("; ") || "no WebAssembly with JSPI"}. Use a current Chrome, Edge or Firefox.`,
                    "err",
                );
                return;
            }
            try {
                await boot(cfg);
            } catch (e) {
                host(`the boot failed: ${(e as Error)?.message ?? e}`, "err");
                console.error(e);
            }
        })();
}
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
                url.searchParams.set("shared-copy", "1");
                if (m.ram) {
                    url.searchParams.set("cpus", String(m.cpus));
                    url.searchParams.set("mem", String(m.mem));
                }
                if (m.system === "linux") {
                    const target = readConfig(url.search);
                    if (target.distroWhy || target.distro.url !== m.image)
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
        void loadTerminalCore().then(core => {
            if (core) root.render(<BranchView core={core} link={link} cfg={readConfig()} bsd={requestedBsd() ?? undefined} boot={openSandbox} />);
        });
    } else openSandbox();
}
