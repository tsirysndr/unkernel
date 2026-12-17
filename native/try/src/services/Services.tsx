// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import type { KernelHandle } from "../../../../js/core/index.ts";
import { try$, tryGuestReady } from "../gateway/session.ts";
import { Command } from "../app/ForwardPort.tsx";
import { finishServiceStart, tabService } from "./startup.ts";
import { ServicePicker } from "./ServicePicker.tsx";
import { clientBundle, clients, duckdbVersions, services, unavailableServices } from "./catalog.ts";
import manager from "./manage.sh?raw";

function terminalOutput(text: string) {
    document.dispatchEvent(new CustomEvent("try-terminal-notice", { detail: text }));
}

export function Services({ vm, visible, close }: { vm: KernelHandle | null; visible: boolean; close: () => void }) {
    const dialog = useRef<HTMLDialogElement>(null);
    const provisionBundle = useRef(new URLSearchParams(location.search).get("services") === "clients");
    const frame = (window.frameElement as HTMLIFrameElement | null)?.dataset;
    const dedicated = tabService;
    const [selected, setSelected] = useState(
        dedicated?.name ?? (provisionBundle.current ? clientBundle : "PostgreSQL"),
    );
    const bundle = selected === clientBundle;
    const [version, setVersion] = useState(dedicated ? frame!.serviceVersion! : "Debian package");
    const [busy, setBusy] = useState<"status" | "action" | null>(null);
    const [output, setOutput] = useState("");
    const request = useRef(0);
    const service = services.find((s) => s.name === selected);
    const embedded = selected === "DuckDB";
    const unavailable = unavailableServices[selected];
    const versions = service
        ? [...(service.native ? ["Debian package"] : []), ...service.versions]
        : embedded
          ? duckdbVersions
          : [];
    const postgresPackage = service?.image === "postgres" && ["17", "18", "19"].includes(version);
    const native = service?.native && version === "Debian package" ? service.native : undefined;
    const container =
        "try-" +
        (service?.containerId ?? (service?.name || "").toLowerCase().replace(/[^a-z0-9]+/g, "-")) +
        "-" +
        version.toLowerCase();
    function choose(name: string) {
        const next = services.find((s) => s.name === name);
        setSelected(name);
        setVersion(next?.native ? "Debian package" : (next?.versions[0] ?? duckdbVersions[0]!));
    }
    async function run(action: "start" | "stop" | "install" | "status" | "logs") {
        if (!vm) {
            setOutput("Waiting for Debian to boot…");
            return;
        }
        const id = ++request.current;
        const kind = postgresPackage ? "postgres-package" : native ? "native" : service ? "container" : embedded ? "duckdb" : bundle ? "clients" : "client";
        const args = [action, kind, native?.init || (service ? container : selected), String(service?.port ?? 0)];
        if (postgresPackage) args.push(version);
        else if (bundle) args.push(duckdbVersions[0]!, ...clients);
        else if (embedded) args.push(version);
        else if (native) args.push(native.pkg);
        else if (service)
            args.push(
                service.image + ":" + version,
                ...(service.env ?? []).flatMap((e) => ["--env", e]),
                ...(service.args ?? []),
            );
        setBusy(action === "status" ? "status" : "action");
        setOutput(
            action === "start" || action === "install"
                ? "Preparing in Debian. The first download can take several minutes…"
                : "Checking…",
        );
        try {
            await tryGuestReady(vm);
            if (id !== request.current) return;
            if (dedicated && action === "start") {
                terminalOutput("\r\nStarting " + selected + " · " + version + "\r\n");
            }
            const process = await vm.spawn("/bin/bash", ["-c", manager, "services", ...args], {
                user: "root",
                pty: false,
            });
            await process.stdin.close();
            let log = "";
            async function drain(stream: ReadableStream<Uint8Array>) {
                const reader = stream.getReader();
                const decoder = new TextDecoder();
                try {
                    for (;;) {
                        const { value, done } = await reader.read();
                        if (done) break;
                        const text = decoder.decode(value, { stream: true });
                        if (dedicated && action === "start") {
                            const printable = text.replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "");
                            terminalOutput(printable.replaceAll("\n", "\r\n"));
                        }
                        log = (log + text).slice(-4500);
                        if (id === request.current) setOutput(log);
                    }
                } finally {
                    reader.releaseLock();
                }
            }
            await Promise.all([drain(process.stdout), drain(process.stderr)]);
            const end = await process.ended;
            if (end.type !== "exit" || end.code !== 0) throw new Error(log.trim() || "Guest command failed.");
        } catch (err) {
            if (id === request.current) setOutput(String(err));
            if (dedicated && action === "start") {
                terminalOutput("\r\nService startup failed. Open Services for details or to retry.\r\n");
            }
        } finally {
            if (dedicated && action === "start") finishServiceStart();
            if (id === request.current) setBusy(null);
        }
    }
    useEffect(() => {
        if (visible) dialog.current?.showModal();
        else if (dialog.current?.open) dialog.current.close();
    }, [visible]);
    useEffect(() => {
        if (dedicated && vm && frame?.startPending) {
            delete frame.startPending;
            void run("start");
        } else if (bundle && vm && provisionBundle.current) {
            provisionBundle.current = false;
            void run("install");
        } else if (!unavailable) void run("status");
        else {
            setOutput("");
            setBusy(null);
        }
        return () => {
            request.current++;
        };
    }, [selected, version, vm]);

    useEffect(() => {
        if (busy || !output.trimEnd().endsWith("Started; waiting for listener")) return;
        const timer = window.setTimeout(() => {
            void run("status");
        }, 5000);
        return () => window.clearTimeout(timer);
    }, [busy, output, selected, version, vm]);

    return (
        <dialog
            className="branch-dialog forward-dialog services-dialog"
            aria-labelledby="services-heading"
            ref={dialog}
            onClose={close}
        >
            <header>
                <h2 id="services-heading">Services</h2>
                <button type="button" aria-label="Close services" onClick={close}>
                    ×
                </button>
            </header>
            <div className="forward-content grid gap-3 whitespace-normal px-4 py-4">
                {dedicated ? (
                    <strong>
                        {selected} · {version}
                    </strong>
                ) : (
                    <ServicePicker value={selected} disabled={busy === "action"} choose={choose} />
                )}
                {!dedicated && versions.length > 0 && (
                    <label className="grid gap-1">
                        Version
                        <select value={version} disabled={!!busy} onChange={(e) => setVersion(e.target.value)}>
                            {versions.map((v) => (
                                <option key={v}>{v}</option>
                            ))}
                        </select>
                    </label>
                )}
                {unavailable ? (
                    <p>{unavailable}</p>
                ) : (
                    <>
                        {bundle && (
                            <p>
                                Install pgcli, mycli, litecli and DuckDB together in this Debian sandbox. All four
                                commands share its terminal, files and network.
                            </p>
                        )}
                        {service && !dedicated && (
                            <p>
                                Start opens a Debian tab for this service. Its installation and startup output appear
                                there.
                            </p>
                        )}
                        {service && !native && !postgresPackage && (
                            <p>
                                Downloads an ARM64 container image on first start. Large databases can exceed this
                                sandbox’s memory or disk.
                            </p>
                        )}
                        {service && (
                            <p>
                                Guest endpoint <code>127.0.0.1:{service.port}</code>. {service.note}
                            </p>
                        )}
                        <div className="flex flex-wrap gap-2">
                            <button
                                data-service-start={dedicated ? "" : undefined}
                                disabled={service && !dedicated ? busy === "action" || !try$.get().link : !!busy || !vm}
                                onClick={() => {
                                    if (service && !dedicated) {
                                        window.top!.document.dispatchEvent(
                                            new CustomEvent("try-launch-service", {
                                                detail: { parent: try$.get().link, name: selected, version },
                                            }),
                                        );
                                        close();
                                    } else void run(service ? "start" : "install");
                                }}
                            >
                                {service ? "Start" : bundle ? "Install bundle" : "Install client"}
                            </button>
                            {service && (
                                <button disabled={!!busy || !vm} onClick={() => void run("stop")}>
                                    {dedicated ? "Stop" : "Stop here"}
                                </button>
                            )}
                            <button disabled={!!busy || !vm} onClick={() => void run("status")}>
                                Refresh status
                            </button>
                            {service && !native && (
                                <button disabled={!!busy || !vm} onClick={() => void run("logs")}>
                                    Logs
                                </button>
                            )}
                        </div>
                        <pre role="status" className="max-h-48 overflow-auto whitespace-pre-wrap">
                            {output}
                        </pre>
                        {!service && !bundle && (
                            <Command
                                label="Run in terminal"
                                command={embedded ? "duckdb-" + version + " workspace.duckdb" : selected}
                            />
                        )}
                    </>
                )}
            </div>
        </dialog>
    );
}
