// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import type { KernelHandle } from "../../../../js/core/index.ts";
import { tryGuestReady } from "../gateway/session.ts";
import { Command } from "../app/ForwardPort.tsx";
import { clients, duckdbVersions, services } from "./catalog.ts";
import manager from "./manage.sh?raw";

export function Services({ vm, close }: { vm: KernelHandle | null; close: () => void }) {
    const dialog = useRef<HTMLDialogElement>(null);
    const [selected, setSelected] = useState("PostgreSQL");
    const [version, setVersion] = useState("Debian package");
    const [busy, setBusy] = useState(false);
    const [output, setOutput] = useState("");
    const request = useRef(0);
    const service = services.find((s) => s.name === selected);
    const embedded = selected === "DuckDB";
    const unavailable = selected === "TigerBeetle";
    const versions = service
        ? [...(service.native ? ["Debian package"] : []), ...service.versions]
        : embedded
          ? duckdbVersions
          : [];
    const native = service?.native && version === "Debian package" ? service.native : undefined;
    const container =
        "try-" + (service?.name || "").toLowerCase().replace(/[^a-z0-9]+/g, "-") + "-" + version.toLowerCase();
    function choose(name: string) {
        const next = services.find((s) => s.name === name);
        setSelected(name);
        setVersion(next?.native ? "Debian package" : (next?.versions[0] ?? duckdbVersions[0]!));
    }
    async function run(action: "start" | "stop" | "install" | "status" | "logs") {
        if (!vm) { setOutput("Waiting for Debian to boot…"); return; }
        const id = ++request.current;
        const kind = native ? "native" : service ? "container" : embedded ? "duckdb" : "client";
        const args = [action, kind, native?.init || (service ? container : selected), String(service?.port ?? 0)];
        if (embedded) args.push(version);
        else if (native) args.push(native.pkg);
        else if (service)
            args.push(
                ...(service.env ?? []).flatMap((e) => ["--env", e]),
                service.image + ":" + version,
                ...(service.args ?? []),
            );
        setBusy(true);
        setOutput(
            action === "start" || action === "install"
                ? "Preparing in Debian. The first download can take several minutes…"
                : "Checking…",
        );
        try {
            await tryGuestReady(vm);
            if (id !== request.current) return;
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
                        log = (log + decoder.decode(value, { stream: true })).slice(-4500);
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
        } finally {
            if (id === request.current) setBusy(false);
        }
    }
    useEffect(() => {
        dialog.current?.showModal();
    }, []);
    useEffect(() => {
        if (!unavailable) void run("status");
        else {
            setOutput("");
            setBusy(false);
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
                <h2 id="services-heading">Debian services</h2>
                <button type="button" aria-label="Close services" onClick={close}>
                    ×
                </button>
            </header>
            <div className="forward-content grid gap-3 whitespace-normal px-4 py-4">
                <label className="grid gap-1">
                    Service or client
                    <select value={selected} disabled={busy} onChange={(e) => choose(e.target.value)}>
                        <optgroup label="Background services">
                            {[...services.map((s) => s.name), "TigerBeetle"].sort().map((name) => (
                                <option key={name}>{name}</option>
                            ))}
                        </optgroup>
                        <optgroup label="Database clients">
                            {["DuckDB", ...clients].map((name) => (
                                <option key={name}>{name}</option>
                            ))}
                        </optgroup>
                    </select>
                </label>
                {versions.length > 0 && (
                    <label className="grid gap-1">
                        Version
                        <select value={version} disabled={busy} onChange={(e) => setVersion(e.target.value)}>
                            {versions.map((v) => (
                                <option key={v}>{v}</option>
                            ))}
                        </select>
                    </label>
                )}
                {unavailable ? (
                    <p>TigerBeetle requires io_uring. This Debian sandbox kernel has it disabled.</p>
                ) : (
                    <>
                        {service && !native && (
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
                            <button disabled={busy || !vm} onClick={() => void run(service ? "start" : "install")}>
                                {service ? "Start" : "Install client"}
                            </button>
                            {service && (
                                <button disabled={busy || !vm} onClick={() => void run("stop")}>
                                    Stop
                                </button>
                            )}
                            <button disabled={busy || !vm} onClick={() => void run("status")}>
                                Refresh status
                            </button>
                            {service && !native && (
                                <button disabled={busy || !vm} onClick={() => void run("logs")}>
                                    Logs
                                </button>
                            )}
                        </div>
                        <pre role="status" className="max-h-48 overflow-auto whitespace-pre-wrap">
                            {output}
                        </pre>
                        {!service && (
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
