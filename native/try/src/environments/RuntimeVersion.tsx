// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useRef, useState } from "react";
import type { KernelHandle } from "../../../../js/core/index.ts";
import { prepareRuntime, runtimeChoices, selectedRuntime } from "./runtime.ts";

export function RuntimeVersion({ vm, runtime }: { vm: KernelHandle | null; runtime: NonNullable<ReturnType<typeof selectedRuntime>> }) {
    const dialog = useRef<HTMLDialogElement>(null);
    const [version, select] = useState(runtime.version);
    const [active, setActive] = useState(runtime.version);
    const [busy, setBusy] = useState(false);
    const [status, setStatus] = useState("");
    const choices = runtimeChoices.find(tool => tool.id === runtime.id)!;

    async function apply() {
        const url = new URL(location.href);
        url.searchParams.set("version", version);
        const next = selectedRuntime(url.searchParams);
        if (!next || !vm || busy) return;
        setBusy(true);
        setStatus("Preparing " + next.name + " " + version + "…");
        try {
            await prepareRuntime(vm, next, text => setStatus(previous => (previous + "\n" + text.trim()).slice(-4000)));
            history.replaceState(history.state, "", url);
            setActive(version);
            setStatus("Ready. Run mise current in your project to inspect the selected version.");
        } catch (error) {
            setStatus(previous => previous + "\n" + String(error));
        } finally {
            setBusy(false);
        }
    }

    return <>
        <button type="button" disabled={!vm} onClick={() => dialog.current?.showModal()}>Runtime version</button>
        <dialog ref={dialog} className="branch-dialog" aria-label="Runtime version">
            <header><h2>{runtime.name} version</h2><button aria-label="Close" onClick={() => dialog.current?.close()}>×</button></header>
            <div className="grid gap-3 p-4 whitespace-normal">
                <label>Project version <select value={version} disabled={busy} onChange={e => select(e.target.value)}>
                    {choices.versions.map(value => <option key={value}>{value}</option>)}
                </select></label>
                <button type="button" disabled={busy || !vm} onClick={() => void apply()}>{busy ? "Preparing…" : active === version ? "Prepare version" : "Switch version"}</button>
                {status && <pre className="max-h-44 overflow-auto whitespace-pre-wrap" role="status">{status}</pre>}
            </div>
        </dialog>
    </>;
}
