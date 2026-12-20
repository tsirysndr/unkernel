// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The page: a slim bar on top (#try-bar: the image's name, the ssh command
// with Copy, Rex, Herdr and Share buttons, the tunnel's state as a coloured
// dot, the tailnet address once joined, and a JIT badge) and one wterm terminal filling the rest
// (#try-term; the terminal wiring of the desktop's terminals, term.ts).
// While the kernel boots the terminal shows the host's lines and the
// kernel's console (boot.ts, through session.ts onTryBootOutput()); once the
// guest is set up (tryGuestReady(): user space runs, the sandbox prompt is
// in place) it runs the default user's login shell on a pty below the boot
// log (vm.spawn(), as the gateway's /terminals), spawned again whenever it
// exits, until the kernel stops.
import { loadSnapshot, RestartFromSnapshot } from "../branches/local-snapshot.ts";
import { Snapshots } from "../branches/Snapshots.tsx";
import { rememberRepository, type RepositoryVisit } from "../sandbox/repository-history.ts";
import { openPublicRepository } from "../sandbox/repository.ts";
import { publishConsole } from "../branches/branch-console.ts";
import { BranchIcon, BranchGraph } from "../branches/BranchGraph.tsx";
import { serveToolbar, type ToolbarState, type ToolbarActions } from "../branches/branch-toolbar.ts";
import { RuntimeVersion } from "../environments/RuntimeVersion.tsx";
import { prepareRuntime } from "../environments/runtime.ts";
import openWebProject from "../../environments/open-web.sh?raw";
import { DevelopmentPreview } from "./DevelopmentPreview.tsx";
import { Network } from "./Network.tsx";
import { initialServiceStart, serviceLogInput } from "../services/startup.ts";
import { MountFolder } from "../folders/MountFolder.tsx";
import { Services } from "../services/Services.tsx";
import { ForwardPort } from "./ForwardPort.tsx";
import { ShareButton } from "../branches/Share.tsx";
import { capture, newBranch, takeTerminal } from "../branches/branch.ts";
import { ImageCache } from "../images/ImageCache.tsx";
import type { CacheImage } from "../../../../js/web/image-cache.ts";
import type { GhosttyCore } from "@wterm/ghostty";
import { WTerm } from "@wterm/dom";
import { lazy, Suspense, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { KernelHandle, Pty } from "../../../../js/core/index.ts";
import { bannerOnPty, type TryConfig } from "./config.ts";
import { copy, onTryBootOutput, termSize, try$, tryGuestReady, useTry, type TryPhase } from "../gateway/session.ts";
import { bindTerminal, setTermFont, TERM_OPTIONS, termPixels } from "../sandbox/term.ts";

const TryMonitor = lazy(() => import("../monitoring/TryMonitor.tsx"));

const DIM = "\x1b[90m",
    RED = "\x1b[31m",
    OFF = "\x1b[0m";
const FONT_PX = 16;
/** The output pump yields a task every so often, so typing stays responsive (web/src/wterms.ts). */
const SLICE_MS = 16,
    SLICE_BYTES = 262144;
const SPAWN_TIMEOUT_MS = 120_000;

const delay = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

/** A task boundary that background tabs do not throttle. */
const yieldTask = () =>
    new Promise<void>((resolve) => {
        const ch = new MessageChannel();
        ch.port1.onmessage = () => {
            ch.port1.close();
            resolve();
        };
        ch.port2.postMessage(0);
    });

function revealPrompt(el: HTMLElement): void {
    el.scrollTop = el.scrollHeight;
    el.querySelector("textarea")?.focus({ preventScroll: true });
}

/** The terminal: the boot's console, then the shell, spawned again when it exits. */
let currentPty: string | undefined;

function runTerminal(el: HTMLElement, cfg: TryConfig, core: GhosttyCore): () => void {
    setTermFont(el, FONT_PX);
    let shell: Pty | null = null,
        gone = false,
        booting = true;

    /** The kernel, once boot.ts made it (its console takes what is typed while booting). */
    const kernel = () => try$.get().vm ?? undefined;
    const canFocus = () => !cfg.coarse && !el.closest("[inert]") && !window.frameElement?.closest("[inert]");

    const input = (d: string | Uint8Array) => {
        if (serviceLogInput(d)) return;
        if (shell) void shell.write(d).catch(() => {});
        else if (booting) kernel()?.write(d);
    };

    const mirror = publishConsole(input);
    const term = new WTerm(el, {
        ...TERM_OPTIONS, core,
        onData: input,
        onBinary: (d) => {
            if (!serviceLogInput(d) && shell) void shell.write(d).catch(() => {});
        },
        onResize: (cols, rows) => {
            termSize.cols = cols;
            termSize.rows = rows;
            const px = termPixels(el, term);
            if (shell) shell.resize(cols, rows, px.x, px.y);
            else kernel()?.resize(cols, rows);
        },
    });
    const dispose = bindTerminal(el, term, core);
    let early: (string | Uint8Array)[] | null = [];

    const write = (d: string | Uint8Array) => {
        mirror.write(d);
        if (early) early.push(d);
        else if (!gone) term.write(d);
    };

    void term.init().then(() => {
        if (gone) return;
        const q = early ?? [];
        early = null;
        for (const d of q) term.write(d);
        el.querySelector("textarea")?.setAttribute("enterkeyhint", "enter");
        termSize.cols = term.cols;
        termSize.rows = term.rows;
        if (canFocus()) term.focus();
    });

    // The host's lines and the kernel's console while it boots, then the shell.
    const offOutput = onTryBootOutput(write);
    const serviceOutput = (event: Event) => write((event as CustomEvent<string>).detail);
    document.addEventListener("try-terminal-notice", serviceOutput);
    let seen: KernelHandle | null = null;

    const onVm = () => {
        mirror.register(try$.get().link);
        const vm = try$.get().vm;
        if (!vm || vm === seen) return;
        seen = vm;
        void tryGuestReady(vm).then(() => {
            if (!gone && seen === vm) void shells(vm);
        });
    };

    const offTry = try$.subscribe(onVm);
    onVm();

    async function pump(s: Pty) {
        const reader = s.output.getReader();
        let since = performance.now(),
            bytes = 0;
        let first = true;
        try {
            for (;;) {
                const r = await reader.read();
                if (r.done) return;
                if (gone) {
                    void reader.cancel();
                    return;
                }
                write(r.value);
                if (first) {
                    first = false;
                    requestAnimationFrame(() => {
                        if (shell !== s || gone) return;
                        el.scrollTop = el.scrollHeight;
                        if (canFocus()) revealPrompt(el);
                    });
                }
                bytes += r.value.length;
                if (bytes >= SLICE_BYTES || performance.now() - since >= SLICE_MS) {
                    await yieldTask();
                    since = performance.now();
                    bytes = 0;
                }
            }
        } catch {
            /* the session failed: `ended` says why */
        }
    }

    async function shells(vm: KernelHandle) {
        booting = false;
        offOutput();
        let exited = false;
        void vm.exited.then(() => {
            exited = true;
        });
        let cwd: string | undefined;
        if (cfg.runtime) {
            write("\r\n[host] Preparing " + cfg.runtime.name + " " + cfg.runtime.version + "…\r\n");
            try { cwd = await prepareRuntime(vm, cfg.runtime, write); }
            catch (error) { write("[host] " + String(error) + "\r\n"); }
        }
        if (cfg.dev && cfg.dev !== "nix") {
            write("\r\n[host] Preparing " + cfg.dev + " on port 8000…\r\n");
            try {
                const result = await vm.exec("/bin/bash", ["-c", openWebProject, "open-project", cfg.dev], {user: "user", timeout: 180000});
                if (result.exitCode !== 0) throw Error(result.stderr.trim() || result.stdout.trim());
                cwd = "/home/user/projects/" + cfg.dev;
                write("[host] " + cwd + " · use Preview app to open the server.\r\n");
            } catch (error) {
                write("[host] Project setup failed: " + String(error) + "\r\n");
            }
        }
        if (cfg.repository) {
            const extras = cfg.distro.name === "debian" ? "Neofetch, zoxide, Atuin and the eza alias" : "Neofetch, zoxide and Atuin";
            write(`\r\n[host] Enable ${extras} with: source /etc/unkernel-extras.bash\r\n`);
            write(cfg.repositoryMode === "clone" ? "\r\n[host] Cloning public repository…\r\n" : "\r\n[host] Mounting public repository with ArtifactFS…\r\n");
            try {
                const selection = (window.frameElement as HTMLElement | null)?.dataset.repositorySelection;
                const initialize = !cfg.id || selection === JSON.stringify([cfg.id, cfg.repository, cfg.repositoryMode]);
                cwd = await openPublicRepository(vm, cfg.repository, initialize, cfg.repositoryMode, write);
                const { link, name } = try$.get();
                const visit: RepositoryVisit = { slug: cfg.repository, distro: cfg.distro.name === "nixos" ? "nixos" : "debian",
                    mode: cfg.repositoryMode, time: Date.now(), link, name, search: location.search };
                rememberRepository(visit);
                const branch = cfg.repositoryMode === "clone"
                    ? ["git", "-C", cwd, "rev-parse", "--abbrev-ref", "HEAD"]
                    : ["cat", "/home/user/.local/share/unkernel-repo-launcher/branch"];
                void vm.exec(branch[0]!, branch.slice(1), { user: "user", timeout: 15000 }).then(result => {
                    const label = result.stdout.trim();
                    if (result.exitCode === 0 && label) rememberRepository({ ...visit, branch: label });
                }).catch(() => {});
            } catch (error) {
                const message = String(error).replace(/[\x00-\x1f\x7f-\x9f]/g, " ");
                write("\r\n[host] " + message + "\r\n");
            }
        }
        await initialServiceStart;
        if (gone || exited) return;
        write(`\r\n${DIM}[host] Opening the login shell…${OFF}\r\n`);
        term.fit();
        while (!gone && !exited) {
            try {
                const px = termPixels(el, term);
                const resumed = takeTerminal();
                // Enter a FUSE mount as its owner. kwtty applies its cwd option before dropping privileges.
                const command = cwd ? ["-c", 'cd "$1" || cd "$HOME"; exec /bin/bash -l', "repo-shell", cwd] : [];
                shell = resumed
                    ? await vm.attach(resumed, { cols: term.cols, rows: term.rows })
                    : await vm.spawn(cwd ? "/bin/sh" : undefined, command, {
                          ...(cwd && { user: "user" }),
                          detachable: true,
                          env: bannerOnPty(cfg.distro) ? {} : { _kw_neofetch: "1" },
                          cols: term.cols,
                          rows: term.rows,
                          xpixel: px.x,
                          ypixel: px.y,
                          timeout: SPAWN_TIMEOUT_MS,
                      });
            } catch (e) {
                if (gone || exited) break;
                write(`\r\n${RED}[host] the shell could not start: ${(e as Error)?.message ?? e}${OFF}\r\n`);
                await delay(3000);
                continue;
            }
            if (gone) {
                void shell.close().catch(() => {});
                break;
            }
            el.scrollTop = el.scrollHeight;
            if (canFocus()) term.focus();
            currentPty = shell.sessionId;
            el.dataset.shellPid = String(shell.pid);
            await pump(shell);
            delete el.dataset.shellPid;
            currentPty = undefined;
            await shell.ended.catch(() => {});
            shell = null;
            if (gone || exited) break;
            write(`\r\n${DIM}[host] the shell exited; starting a new one${OFF}\r\n`);
            await delay(400);
        }
        if (exited && !gone)
            write(`\r\n${RED}[host] the machine stopped. Reload the page for a new sandbox.${OFF}\r\n`);
    }

    return () => {
        gone = true;
        dispose();
        mirror.close();
        document.removeEventListener("try-terminal-notice", serviceOutput);
        offTry();
        offOutput();
        void shell?.close().catch(() => {});
    };
}

const DOT: Record<TryPhase, string> = {
    off: "#555",
    registering: "#f5a524",
    connecting: "#f5a524",
    online: "#45d483",
    offline: "#ff6166",
    failed: "#ff6166",
    expired: "#ff6166",
};
const WORD: Record<TryPhase, string> = {
    off: "off",
    registering: "registering",
    connecting: "connecting",
    online: "online",
    offline: "offline",
    failed: "failed",
    expired: "expired",
};

export function TryBar({
    bsd,
    bsdImage,
    diskImage,
    herdrReady: localHerdrReady = true,
    cfg,
    remote,
    legacy,
}: {
    legacy?: boolean;
    remote?: { state: ToolbarState; actions: ToolbarActions };
    bsd?: string;
    bsdImage?: string;
    diskImage?: CacheImage;
    herdrReady?: boolean;
    cfg: TryConfig;
}) {
    const distro = cfg.distro;
    const cacheImage = bsd
        ? (remote?.state.diskImage ?? diskImage)
        : distro?.segmented
          ? { url: new URL(distro.url, location.href).href, size: distro.size, sharedSources: distro.sharedSources }
          : undefined;

    const local = useTry((s) => s);

    const v = remote?.state.view ?? local;
    const vm = local.vm;
    const cpus = remote?.state.cpus ?? vm?.stats().cpus;
    const herdrReady = remote?.state.herdrReady ?? localHerdrReady;
    const branchImage = remote?.state.image ?? (bsd ? bsdImage : cfg.layer?.url ?? distro.url);

    const restart = useContext(RestartFromSnapshot);
    const actions = useMemo<ToolbarActions>(
        () =>
            remote?.actions ?? {
                async restoreSnapshot() {
                    const state = await loadSnapshot(v.link);
                    if (!state || state.image !== branchImage || state.system !== (bsd ?? "linux"))
                        throw new Error("This snapshot requires its original base image.");
                    if (!restart) throw new Error("Restore is unavailable in this tab.");
                    await restart(v.link, state);
                },
                async capture(programs, publishing) {
                    if (!vm || !branchImage) throw new Error("Sandbox is not ready");
                    return capture(vm, bsd ?? "linux", branchImage, currentPty, programs, publishing, !!cfg.layer);
                },
                subscribe(update, fail) {
                    let stopped = false,
                        cleanup: (() => void) | undefined;
                    void import("../monitoring/TryMonitor.tsx")
                        .then(({ subscribeMonitor }) => {
                            if (stopped) return;
                            if (!vm) {
                                fail("Sandbox is not ready");
                                return;
                            }
                            cleanup = subscribeMonitor(vm, bsd)(update, fail);
                        })
                        .catch((error) => {
                            if (!stopped) fail(String(error));
                        });
                    return () => {
                        stopped = true;
                        cleanup?.();
                    };
                },
            },
        [remote?.actions, vm, branchImage, bsd, restart, v.link, cfg.layer],
    );

    const server = useRef<ReturnType<typeof serveToolbar> | undefined>(undefined);

    const state = useMemo<ToolbarState>(() => {
        const { vm: _vm, ...view } = local;
        return { view, cpus, image: branchImage, diskImage, herdrReady, publicSnapshots: true };
    }, [local, cpus, branchImage, diskImage, herdrReady]);

    const latest = useRef(state);

    useLayoutEffect(() => {
        latest.current = state;
        server.current?.publish();
    }, [state]);

    useEffect(() => {
        if (remote || !local.link || typeof BroadcastChannel === "undefined") return;
        server.current = serveToolbar(local.link, () => latest.current, actions);
        return () => {
            server.current?.close();
            server.current = undefined;
        };
    }, [local.link, remote, actions]);

    const [networkOpen, setNetworkOpen] = useState(false);
    const serviceFrame = (window.frameElement as HTMLIFrameElement | null)?.dataset;
    useEffect(() => {
        if (serviceFrame?.serviceKey && local.link) {
            try {
                localStorage.setItem(serviceFrame.serviceKey, local.link);
                if (new URLSearchParams(location.search).has("studioTools"))
                    localStorage.setItem(serviceFrame.serviceKey + ".studioTools", "1");
                localStorage.setItem(serviceFrame.serviceKey + ".layers", cfg.layer ? "1" : "0");
            } catch { /* Session-only tab. */ }
        }
    }, [serviceFrame, local.link, cfg.layer]);
    const [servicesOpen, setServicesOpen] = useState(() => ["1", "clients"].includes(new URLSearchParams(location.search).get("services") ?? ""));
    useEffect(() => {
        const page = document.documentElement;
        page.dataset.servicesHost = remote ? "remote" : "local";
        const open = () => {
            delete page.dataset.openServices;
            setServicesOpen(true);
        };
        if (page.dataset.openServices) open();
        document.addEventListener("try-services", open);
        return () => {
            delete page.dataset.servicesHost;
            document.removeEventListener("try-services", open);
        };
    }, [remote]);
    const [folderOpen, setFolderOpen] = useState(false);
    useEffect(() => {
        if (bsd || remote) return;
        const page = document.documentElement;
        const notify = () => window.top?.dispatchEvent(new Event("sandbox-shell-availability"));
        const open = () => setFolderOpen(true);
        page.dataset.localFolder = vm ? "ready" : "booting";
        document.addEventListener("try-local-folder", open);
        notify();
        return () => {
            delete page.dataset.localFolder;
            document.removeEventListener("try-local-folder", open);
            notify();
        };
    }, [bsd, remote, vm]);
    const [forwardOpen, setForwardOpen] = useState(false);

    const supportsRex = bsd !== "netbsd" && bsd !== "openbsd";

    const [monitorOpen, setMonitorOpen] = useState(false);

    const [snapshotsOpen, setSnapshotsOpen] = useState(false);
    const [graphOpen, setGraphOpen] = useState(false);

    const createDialog = useRef<HTMLDialogElement>(null);

    const [createOpen, setCreateOpen] = useState(false);

    useLayoutEffect(() => {
        if (createOpen) createDialog.current?.showModal();
    }, [createOpen]);

    const [branchBusy, setBranchBusy] = useState(false);

    const [branchError, setBranchError] = useState("");

    async function branch(description: string) {
        if (cpus == null || !branchImage || branchBusy) return;
        setBranchBusy(true);
        setBranchError("");
        try {
            await newBranch(v.instance, actions.capture, description);
        } catch (e) {
            setBranchError(e instanceof Error ? e.message : String(e));
        } finally {
            setBranchBusy(false);
        }
    }

    // Which button copied last, and what it says for 1.5 s.
    const [copied, setCopied] = useState<{ id: string; word: "Copied" | "Copy failed" } | null>(null);

    useEffect(() => {
        if (!copied) return;
        const t = setTimeout(() => setCopied(null), 1500);
        return () => clearTimeout(t);
    }, [copied]);

    // "name@host" of the ssh command; Rex connects to ssh://name@host, Herdr to name@host.
    const target = v.ssh.replace(/^ssh\s+/, "");

    const copyButton = (id: string, label: string, text: string, title: string) => (
        <button
            id={id}
            type="button"
            title={title}
            aria-label={label}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
                void copy(text).then((ok) => setCopied({ id, word: ok ? "Copied" : "Copy failed" }));
            }}
        >
            {copied?.id === id ? copied.word : label}
        </button>
    );

    const tailnet =
        v.tailnet.state === "running" ? v.tailnet.ip : v.tailnet.state === "failed" ? "tailnet: not joined" : "";
    return (
        <div id="try-bar">
            <span className="group" title={`tunnel ${WORD[v.phase]}${v.error ? `: ${v.error}` : ""}`}>
                {v.restoring && v.phase === "registering" ? (
                    <span aria-hidden="true" className="restore-spinner" />
                ) : (
                    <span aria-hidden="true" className="dot" style={{ background: DOT[v.phase] }} />
                )}
                <span className="dim">{v.restoring && v.phase === "registering" ? "reopening" : WORD[v.phase]}</span>
            </span>
            {folderOpen && vm && !bsd && !remote && <MountFolder vm={vm} close={() => setFolderOpen(false)} />}
            {v.ssh ? (
                <span className="group">
                    <span
                        id="try-distro"
                        className="dim"
                        title="the image this sandbox boots (?distro=; it is part of the link)"
                    >
                        {bsd ?? cfg.distro.name}
                    </span>
                    <code id="try-ssh">{v.ssh}</code>
                    {v.phase === "expired" ? (
                        <button
                            type="button"
                            title={`${v.error ?? "The sandbox is gone"}. Reload the page to get a new name.`}
                            onClick={() => location.reload()}
                        >
                            Reload
                        </button>
                    ) : (
                        <>
                            {copyButton("try-copy", "Copy SSH", v.ssh, `Copy the ssh command: ${v.ssh}`)}
                            {supportsRex &&
                                copyButton(
                                    "try-copy-rex",
                                    "Copy Rex",
                                    `ssh://${target}`,
                                    `Copy the Rex server address ssh://${target} (Rex: Connect to server, or rex -S ssh://${target})`,
                                )}
                            {!herdrReady ? (
                                <button type="button" disabled title="Waiting for the guest login service">
                                    Copy Herdr
                                </button>
                            ) : (
                                copyButton(
                                    "try-copy-herdr",
                                    "Copy Herdr",
                                    target,
                                    `Copy the Herdr host ${target} (Herdr: Add host over SSH)`,
                                )
                            )}
                            <button
                                id="try-network"
                                type="button"
                                className="shrink-0"
                                aria-haspopup="dialog"
                                disabled={!!remote || v.tailnet.state !== "running"}
                                title={remote ? "Open Network in the hosting sandbox tab" :
                                    v.tailnet.state === "running" ? "Join this sandbox’s private network" : "Waiting for the sandbox network"}
                                onClick={() => setNetworkOpen(true)}
                            >
                                Network
                            </button>
                            {networkOpen && <Network ip={v.tailnet.ip} close={() => setNetworkOpen(false)} />}
                            <button id="try-forward" type="button" aria-haspopup="dialog" onClick={() => setForwardOpen(true)}>
                                Forward port
                            </button>
                            {forwardOpen && (
                                <ForwardPort target={target} rex={supportsRex} close={() => setForwardOpen(false)} />
                            )}
                            <button
                                type="button"
                                id="try-new-branch"
                                className="branch-action"
                                disabled={cpus == null || !branchImage || branchBusy}
                                aria-busy={branchBusy}
                                title={
                                    bsd
                                        ? "Boot a new sandbox from this filesystem"
                                        : "Resume a copy of this running sandbox"
                                }
                                aria-haspopup="dialog"
                                onClick={() => setCreateOpen(true)}
                            >
                                <BranchIcon add /> New branch
                            </button>
                            <button
                                type="button"
                                id="try-branches"
                                className="branch-action"
                                aria-haspopup="dialog"
                                onClick={() => setGraphOpen(true)}
                            >
                                <BranchIcon /> Branches
                            </button>
                            <button type="button" disabled={!v.link || !branchImage || cpus == null} aria-haspopup="dialog"
                                onClick={() => setSnapshotsOpen(true)}>Snapshot</button>
                            {snapshotsOpen && branchImage && <Snapshots link={v.link} system={bsd ?? "linux"}
                                restoreSnapshot={actions.restoreSnapshot} capture={actions.capture} close={() => setSnapshotsOpen(false)} />}
                            <button
                                type="button"
                                className="branch-action"
                                aria-label="Monitor sandbox"
                                title="Monitor sandbox (M in tab bar)"
                                data-monitor-shortcut=""
                                aria-haspopup="dialog"
                                disabled={cpus == null}
                                onClick={() => setMonitorOpen(true)}
                            >
                                <svg
                                    aria-hidden="true"
                                    width="16"
                                    height="16"
                                    viewBox="0 0 24 24"
                                    fill="none"
                                    stroke="currentColor"
                                    strokeWidth="1.7"
                                >
                                    <path d="M2 12h5l3-8 4 16 3-8h5" />
                                </svg>
                            </button>
                            {monitorOpen && cpus != null && (
                                <Suspense fallback={<span role="status">Opening monitor…</span>}>
                                    <TryMonitor
                                        subscribe={actions.subscribe}
                                        cpus={cpus}
                                        name={v.name}
                                        id={v.instance}
                                        bsd={bsd}
                                        close={() => setMonitorOpen(false)}
                                    />
                                </Suspense>
                            )}
                            {createOpen && (
                                <dialog
                                    ref={createDialog}
                                    className="branch-dialog"
                                    aria-labelledby="create-branch-title"
                                    onClose={() => setCreateOpen(false)}
                                >
                                    <header>
                                        <h2 id="create-branch-title">
                                            <BranchIcon add /> New branch
                                        </h2>
                                    </header>
                                    <form
                                        className="branch-form"
                                        onSubmit={(e) => {
                                            e.preventDefault();
                                            const description = String(
                                                new FormData(e.currentTarget).get("description") ?? "",
                                            ).trim();
                                            createDialog.current?.close();
                                            void branch(description);
                                        }}
                                    >
                                        <label htmlFor="branch-description">
                                            Description <span>(optional)</span>
                                        </label>
                                        <textarea autoFocus id="branch-description" name="description" rows={3} />
                                        <footer>
                                            <button type="button" onClick={() => createDialog.current?.close()}>
                                                Cancel
                                            </button>
                                            <button type="submit">Create</button>
                                        </footer>
                                    </form>
                                </dialog>
                            )}
                            {graphOpen && <BranchGraph id={v.instance} close={() => setGraphOpen(false)} />}
                            {branchBusy && <span role="status">Copying sandbox…</span>}
                            {branchError && (
                                <span role="alert" className="err">
                                    {branchError}
                                </span>
                            )}
                            {v.link && (
                                <ShareButton
                                    publisher={v.link}
                                    distro={bsd ?? distro.name}
                                    linux={!bsd}
                                    capture={actions.capture}
                                    ready={
                                        !legacy &&
                                        (!remote || !!remote.state.publicSnapshots) &&
                                        cpus != null &&
                                        !!branchImage
                                    }
                                />
                            )}
                        </>
                    )}
                </span>
            ) : v.stillOpen ? (
                <span className="group">
                    <span className="err truncate" title={v.error}>
                        {v.error ?? "that sandbox is still open"}
                    </span>
                    <button
                        id="try-reload"
                        type="button"
                        title="Retry opening this sandbox"
                        onClick={() => location.reload()}
                    >
                        Reload
                    </button>
                </span>
            ) : (
                <span role="status" className="dim truncate">
                    {v.phase === "failed"
                        ? (v.error ?? "Registration failed")
                        : v.restoring
                          ? "reopening the sandbox…"
                          : "registering with the gateway…"}
                </span>
            )}
            {(servicesOpen || serviceFrame?.serviceName) && !bsd && distro.name === "debian" && !remote &&
                <Services vm={vm} visible={servicesOpen} close={() => setServicesOpen(false)} />}
            {cfg.runtime && !remote && <RuntimeVersion vm={vm} runtime={cfg.runtime} />}
            {cfg.dev && cfg.dev !== "nix" && !remote && <DevelopmentPreview vm={vm} project={cfg.dev} />}
            {cfg.layer && <ImageCache image={cfg.layer} distro="Profile tools" label="Tools" />}
            {cacheImage && <ImageCache image={cacheImage} distro={bsd ?? distro?.name ?? "Sandbox"} />}
            {tailnet && (
                <span
                    id="try-tailnet"
                    className="dim hidden truncate sm:inline"
                    title={v.tailnet.state === "running" ? `Private IP address: ${v.tailnet.ip}` : "Sandbox network status"}
                >
                    {tailnet}
                </span>
            )}
            {legacy && (
                <span className="dim">
                    Use the hosting tab for monitoring and branching until it reopens on the current version.
                </span>
            )}
            {cfg.jit && (
                <span id="try-jit" className="badge" title="kwemu's JIT tier is on">
                    JIT
                </span>
            )}
        </div>
    );
}

export function TryApp({ cfg, core }: { cfg: TryConfig; core: GhosttyCore }) {
    const ref = useRef<HTMLDivElement>(null);

    useLayoutEffect(() => runTerminal(ref.current!, cfg, core), [cfg, core]);

    return (
        <div id="try" data-guest-family="linux">
            <TryBar cfg={cfg} />
            <div id="try-terminal-pane">
                <div id="try-term" ref={ref} />
            </div>
        </div>
    );
}
