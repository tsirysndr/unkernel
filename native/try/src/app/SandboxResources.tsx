// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { MAX_DISK_GIB, maxSandboxCpus } from "./config.ts";
import { autoMemoryMiB, isMobile } from "../../../../js/web/memory.ts";

export type Resources = { cpus: number; mem: number; diskGiB?: number };
type Choices = { catalog: Record<string, { size: number }>; titles: Record<string, string>; os: string; current?: Resources; apply?: (values: Resources) => Promise<void> };

export function SandboxResources() {
    const dialog = useRef<HTMLDialogElement>(null);
    const [choices, setChoices] = useState<Choices>();
    const [os, setOs] = useState("debian");
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState("");
    useEffect(() => {
        function open(event: Event) {
            const next = (event as CustomEvent<Choices>).detail;
            setError("");
            setChoices(next);
            setOs(Object.hasOwn(next.catalog, next.os) ? next.os : "debian");
            dialog.current?.showModal();
        }
        document.addEventListener("try-customize-resources", open);
        return () => document.removeEventListener("try-customize-resources", open);
    }, []);
    const bsd = ["freebsd", "openbsd", "netbsd"].includes(os);
    const maxCpu = os === "freebsd" ? 1 : maxSandboxCpus();
    const defaultCpu = Math.min(maxCpu, Math.max(1, Math.min(2, Math.floor((navigator.hardwareConcurrency || 1) / 2))));
    const defaultMem = bsd ? (os === "netbsd" ? 512 : 1024) : autoMemoryMiB({mobile: isMobile()}).mib;
    return <dialog ref={dialog} className="sandbox-resource-dialog" aria-labelledby="resource-heading"
        onCancel={event => { if (busy) event.preventDefault(); }} onClose={() => setChoices(undefined)}>
        {choices && <form key={os} onSubmit={async event => {
            event.preventDefault();
            const data = new FormData(event.currentTarget);
            const resources = { cpus: Number(data.get("cpus") || 1), mem: Number(data.get("mem")),
                ...(!bsd && { diskGiB: Number(data.get("diskGiB")) }) };
            if (choices.apply) {
                if (busy) return;
                setBusy(true);
                setError("");
                try { await choices.apply(resources); dialog.current?.close(); }
                catch (e) { setError(e instanceof Error ? e.message : String(e)); }
                finally { setBusy(false); }
                return;
            }
            dialog.current?.close();
            document.dispatchEvent(new CustomEvent("try-create-sized-sandbox", { detail: { os, resources } }));
        }}>
            <h2 id="resource-heading">{choices.apply ? "Edit sandbox resources" : "New sandbox"}</h2>
            <label>Operating system<select disabled={!!choices.apply || busy} value={os} onChange={e => setOs(e.target.value)}>
                {Object.keys(choices.catalog).map(name => <option key={name} value={name}>{choices.titles[name] || name}</option>)}
            </select></label>
            <label>vCPUs<input name="cpus" type="number" min={1} max={maxCpu} defaultValue={choices.current?.cpus ?? defaultCpu} required disabled={maxCpu === 1} /></label>
            <label>Memory (MiB)<input name="mem" type="number" min={64} max={4096} defaultValue={choices.current?.mem ?? defaultMem} required /></label>
            <label>Writable disk (GiB){bsd
                ? <output>{choices.catalog[os]!.size / 1073741824} · fixed by the BSD image</output>
                : <input name="diskGiB" type="number" min={choices.current?.diskGiB ?? 4} max={MAX_DISK_GIB} defaultValue={choices.current?.diskGiB ?? 4} required />}</label>
            {choices.apply && <p>Applying changes restarts this sandbox and ends its running commands. Your files and sandbox link are kept.</p>}
            {error && <p role="alert">{error}</p>}
            <footer><button type="button" disabled={busy} onClick={() => dialog.current?.close()}>Cancel</button>
                <button type="submit" disabled={busy}>{busy ? "Restarting…" : choices.apply ? "Apply and restart" : "Create sandbox"}</button></footer>
        </form>}
    </dialog>;
}
