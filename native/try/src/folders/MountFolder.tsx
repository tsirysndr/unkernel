// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useLayoutEffect, useRef, useState } from "react";
import type { KernelHandle } from "../../../../js/core/instance.ts";
import type { Mount } from "../../../../js/core/mounts.ts";
import { configuredFolder } from "./folder-rules.ts";

type PickerWindow = Window & {
    showDirectoryPicker?(options: { mode: "read" | "readwrite" }): Promise<FileSystemDirectoryHandle>;
};

const modes = new WeakMap<Mount, string>();

export function MountFolder({ vm, close }: { vm: KernelHandle; close(): void }) {
    const dialog = useRef<HTMLDialogElement>(null);
    const [edits, setEdits] = useState(false);
    const [busy, setBusy] = useState(false);
    const [message, setMessage] = useState("");
    const browser = window as PickerWindow;
    useLayoutEffect(() => { dialog.current?.showModal(); }, []);
    async function choose() {
        setMessage("");
        setBusy(true);
        try {
            const handle = await browser.showDirectoryPicker!({ mode: edits ? "readwrite" : "read" });
            const name = handle.name.replace(/[,/\\\x00-\x1f\x7f]/g, "_");
            if (!name || name === "." || name === "..") throw new Error("Choose a named folder.");
            const path = "/mnt/host/" + name;
            const fs = await configuredFolder(vm, handle, edits, name);
            const mount = await vm.mount(path, fs, { readOnly: !edits, timeout: 120000 });
            modes.set(mount, edits ? "Read and write" : "Read-only");
            setEdits(false);
            setMessage("Mounted " + path);
        } catch (error) {
            if (!(error instanceof DOMException && error.name === "AbortError")) setMessage(String(error));
        } finally { setBusy(false); }
    }
    return <dialog ref={dialog} className="branch-dialog forward-dialog" aria-labelledby="local-folder-title" onClose={close}
        onCancel={event => { if (busy) event.preventDefault(); }} onClick={event => {
            if (event.target === dialog.current && !busy) dialog.current?.close();
        }}>
        <header><h2 id="local-folder-title">Local folders</h2>
            <button type="button" aria-label="Close" disabled={busy} onClick={() => dialog.current?.close()}>×</button></header>
        <div className="forward-content grid gap-3 whitespace-normal px-4 py-4">
            <p>Programs and terminals in this sandbox can read the folder you choose.</p>
            <details><summary>Folder rules (.unkernelignore)</summary>
                <p>In the selected folder, add <code>node_modules/</code> to hide dependencies, or <code>:local /node_modules/</code> to keep them on the sandbox disk. Remount after changing the file.</p>
            </details>
            {typeof browser.showDirectoryPicker === "function" ? <>
                <label className="flex items-center gap-2"><input type="checkbox" checked={edits} disabled={busy}
                    onChange={event => setEdits(event.target.checked)} /> Allow edits to files on this computer</label>
                <button type="button" disabled={busy} onClick={() => void choose()}>Choose folder…</button>
            </> : <p>Open this sandbox in Chrome or Edge to choose a local folder.</p>}
            {[...vm.mounts.values()].filter(m => m.mounted && m.path.startsWith("/mnt/host/")).map(m =>
                <div key={m.path} className="flex flex-wrap items-center justify-between gap-2">
                    <div><code className="break-all">{m.path}</code><small className="block">{modes.get(m)}</small></div>
                    <button type="button" disabled={busy} aria-label={"Unmount " + m.path} onClick={async () => {
                        setBusy(true);
                        try { await m.unmount(); setMessage("Unmounted " + m.path); }
                        catch (error) { setMessage(String(error)); }
                        finally { setBusy(false); }
                    }}>Unmount</button>
                </div>)}
            <span role="status">{busy ? "Working…" : message}</span>
        </div>
    </dialog>;
}
