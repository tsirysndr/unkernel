// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Branch } from "./branch.ts";
import type { ToolbarActions } from "./branch-toolbar.ts";

const API = "/v1/try-shares";
const PART = 8 * 1024 * 1024;

type Meta = {
    distro: string;
    system: string;
    image: string;
    disk: number;
    ram: number;
    gzipBytes?: number;
    terminal?: string;
    cpus: number;
    mem: number;
    expires: number;
};

type Link = { id: string; expires: number };

const size = (bytes: number) => (bytes / 1048576).toFixed(1) + " MiB";

const address = (id: string) => {
    const url = new URL(location.pathname, location.origin);
    const params = new URLSearchParams(location.search);
    for (const key of ["dev", "runtime", "version", "jdk", "otp", "profile", "diskGiB", "cpus", "mem", "layers", "studioTools"]) {
        const value = params.get(key);
        if (value) url.searchParams.set(key, value);
    }
    url.hash = "share=" + id;
    return url.href;
};

const owner = (link: string) => ({ Authorization: "Bearer " + link });

const reader = (id: string) => ({ "X-Share-Id": id });

async function request(path: string, init: RequestInit) {
    const res = await fetch(API + path, { cache: "no-store", ...init });
    if (!res.ok)
        throw new Error(
            res.status === 404
                ? "This share has expired or was revoked."
                : "Snapshot request failed (" + res.status + ").",
        );
    return res;
}

function uploadPart(
    link: string,
    id: string,
    index: number,
    data: Blob,
    progress: (n: number) => void,
    signal: AbortSignal,
) {
    return new Promise<void>((resolve, reject) => {
        signal.throwIfAborted();
        const xhr = new XMLHttpRequest();

        const cancel = () => xhr.abort();

        xhr.open("PUT", API + "/parts/" + index);
        xhr.setRequestHeader("Authorization", "Bearer " + link);
        xhr.setRequestHeader("X-Share-Id", id);
        xhr.upload.onprogress = (e) => progress(e.loaded);
        xhr.onload = () => (xhr.status === 204 ? resolve() : reject(new Error("Upload failed (" + xhr.status + ").")));
        xhr.onerror = xhr.ontimeout = () => reject(new Error("Connection interrupted during upload."));
        xhr.onabort = () => reject(new Error("Upload canceled."));
        xhr.onloadend = () => signal.removeEventListener("abort", cancel);
        signal.addEventListener("abort", cancel, { once: true });
        xhr.timeout = 120000;
        xhr.send(data);
    });
}

function Transfer({ label, done, total }: { label: string; done: number; total: number }) {
    return (
        <div role="status">
            <p>
                {label} · {size(done)} / {size(total)} · {Math.floor((100 * done) / total)}%
            </p>
            <progress aria-label={label} value={done} max={total} />
        </div>
    );
}

export function ShareButton({
    publisher,
    distro,
    linux,
    capture,
    ready,
}: {
    publisher: string;
    distro: string;
    linux: boolean;
    capture: ToolbarActions["capture"];
    ready: boolean;
}) {
    const ref = useRef<HTMLDialogElement>(null);

    const [open, show] = useState(false),
        [programs, include] = useState(false),
        [days, setDays] = useState(1);

    const [busy, setBusy] = useState(false),
        [total, setTotal] = useState(0),
        [done, setDone] = useState(0);

    const [preparing, setPreparing] = useState("Preparing snapshot…");

    const [links, setLinks] = useState<Link[]>([]),
        [error, fail] = useState(""),
        [copied, setCopied] = useState("");

    const controller = useRef<AbortController | null>(null);

    useLayoutEffect(() => {
        if (open) ref.current?.showModal();
    }, [open]);

    useEffect(() => {
        if (!open) return;
        let current = true;
        void request("", { headers: owner(publisher) })
            .then((r) => r.json())
            .then((rows: Link[]) => {
                if (current) setLinks((old) => [...new Map([...rows, ...old].map((r) => [r.id, r])).values()]);
            })
            .catch((e) => {
                if (current) fail(String(e));
            });
        return () => {
            current = false;
        };
    }, [open, publisher]);

    async function revoke(id: string) {
        await request("", { method: "DELETE", headers: { ...owner(publisher), ...reader(id) } });
        setLinks((rows) => rows.filter((row) => row.id !== id));
    }

    async function publish() {
        if (controller.current) return;
        const ctrl = new AbortController();
        controller.current = ctrl;
        fail("");
        setDone(0);
        setTotal(0);
        setPreparing("Preparing snapshot…");
        setBusy(true);
        let pending: Link | undefined;
        try {
            const state = await capture(programs, true);
            if (!programs && state.ram) throw new Error("Reopen the hosting tab before sharing a files-only snapshot.");
            ctrl.signal.throwIfAborted();
            const raw = new Blob(state.ram ? [state.disk, state.ram] : [state.disk]);
            setPreparing("Compressing snapshot…");
            const compressed = await new Response(
                raw.stream().pipeThrough(new CompressionStream("gzip"), { signal: ctrl.signal }),
            ).blob();
            ctrl.signal.throwIfAborted();
            const payload = compressed.size < raw.size ? compressed : raw;
            const response = await request("", {
                method: "POST",
                headers: { ...owner(publisher), "Content-Type": "application/json" },
                body: JSON.stringify({
                    distro,
                    system: state.system,
                    image: state.image,
                    disk: state.disk.size,
                    gzipBytes: payload === compressed ? compressed.size : undefined,
                    ram: state.ram?.size ?? 0,
                    terminal: state.terminal,
                    cpus: state.cpus ?? 1,
                    mem: state.mem ?? 512,
                    days,
                }),
            });
            const link: Link = await response.json();
            pending = link;
            setTotal(payload.size);
            for (let offset = 0; offset < payload.size; offset += PART) {
                await uploadPart(
                    publisher,
                    link.id,
                    offset / PART,
                    payload.slice(offset, offset + PART),
                    (n) => setDone(offset + n),
                    ctrl.signal,
                );
            }
            setLinks((rows) => [link, ...rows]);
            pending = undefined;
        } catch (e) {
            if (pending) await revoke(pending.id).catch(() => {});
            if (!ctrl.signal.aborted) fail(String(e));
        } finally {
            controller.current = null;
            setBusy(false);
        }
    }

    return (
        <>
            <button
                id="try-share"
                disabled={!ready}
                onClick={() => {
                    setLinks([]);
                    fail("");
                    show(true);
                }}
            >
                Share
            </button>
            {open && (
                <dialog
                    className="image-cache-dialog share-dialog"
                    ref={ref}
                    aria-labelledby="share-title"
                    onCancel={(e) => {
                        if (busy) e.preventDefault();
                    }}
                    onClose={() => show(false)}
                >
                    <header>
                        <h2 id="share-title">Share sandbox</h2>
                        <button aria-label="Close" disabled={busy} onClick={() => ref.current?.close()}>
                            ×
                        </button>
                    </header>
                    <p>
                        Anyone with the link can start a private copy of your files. Remove credentials and other
                        sensitive files before sharing.
                    </p>
                    {linux && (
                        <label>
                            <input
                                type="checkbox"
                                disabled={busy}
                                checked={programs}
                                onChange={(e) => include(e.target.checked)}
                            />{" "}
                            Include running programs
                        </label>
                    )}
                    {programs && <p>Process memory can contain passwords, tokens, and terminal history.</p>}
                    <p>
                        <label>
                            Link expires in{" "}
                            <select disabled={busy} value={days} onChange={(e) => setDays(Number(e.target.value))}>
                                <option value={1}>1 day</option>
                                <option value={7}>7 days</option>
                            </select>
                        </label>
                    </p>
                    {busy &&
                        (total ? (
                            <Transfer label="Uploading changes" done={done} total={total} />
                        ) : (
                            <p role="status">{preparing}</p>
                        ))}
                    {error && <p role="alert">{error}</p>}
                    <footer>
                        {busy ? (
                            <button onClick={() => controller.current?.abort()}>Cancel upload</button>
                        ) : (
                            <button onClick={publish}>Create share link</button>
                        )}
                    </footer>
                    {links.map((row) => (
                        <section key={row.id}>
                            <p>Expires {new Date(row.expires * 1000).toLocaleString()}</p>
                            <input
                                aria-label="Share link"
                                readOnly
                                value={address(row.id)}
                                onFocus={(e) => e.target.select()}
                            />
                            <footer>
                                <button
                                    onClick={() =>
                                        void navigator.clipboard.writeText(address(row.id)).then(
                                            () => setCopied(row.id),
                                            (e) => fail(String(e)),
                                        )
                                    }
                                >
                                    {copied === row.id ? "Copied" : "Copy link"}
                                </button>
                                <button onClick={() => void revoke(row.id).catch((e) => fail(String(e)))}>
                                    Revoke
                                </button>
                            </footer>
                        </section>
                    ))}
                </dialog>
            )}
        </>
    );
}

export function SharedLanding({ id, start }: { id: string; start: (m: Meta, state: Branch) => Promise<void> }) {
    const [m, set] = useState<Meta>(),
        [error, fail] = useState(""),
        [busy, loading] = useState(false),
        [done, progress] = useState(0);

    useEffect(() => {
        void request("/read", { headers: reader(id) })
            .then((r) => r.json())
            .then(set)
            .catch((e) => fail(String(e)));
    }, [id]);

    async function restore() {
        if (!m || busy) return;
        loading(true);
        fail("");
        progress(0);
        try {
            const length = m.gzipBytes ?? m.disk + m.ram,
                parts: Blob[] = [];
            for (let offset = 0; offset < length; offset += PART) {
                const response = await request("/parts/" + offset / PART, { headers: reader(id) });
                const part = await response.blob();
                if (part.size !== Math.min(PART, length - offset)) throw new Error("Incomplete snapshot download");
                parts.push(part);
                progress(offset + part.size);
            }
            let data = new Blob(parts);
            if (m.gzipBytes !== undefined) {
                const expected = m.disk + m.ram;
                let expanded = 0;
                const bounded = new TransformStream<Uint8Array, Uint8Array>({
                    transform(chunk, controller) {
                        expanded += chunk.byteLength;
                        if (expanded > expected) throw new Error("Snapshot exceeds its declared size");
                        controller.enqueue(chunk);
                    },
                    flush() {
                        if (expanded !== expected) throw new Error("Incomplete compressed snapshot");
                    },
                });
                data = await new Response(
                    data.stream().pipeThrough(new DecompressionStream("gzip")).pipeThrough(bounded),
                ).blob();
            }
            await start(m, {
                system: m.system,
                image: m.image,
                disk: data.slice(0, m.disk),
                ram: m.ram ? data.slice(m.disk) : undefined,
                terminal: m.terminal,
            });
        } catch (e) {
            fail(String(e));
            loading(false);
        }
    }

    return (
        <main className="shared-landing grid min-h-dvh place-items-center bg-[#090a0c]">
            <section className="image-cache-dialog share-dialog">
                <h1>Shared sandbox</h1>
                {m ? (
                    <>
                        <p>
                            {m.distro} · {size(m.gzipBytes ?? m.disk + m.ram)} download ·{" "}
                            {m.ram ? "Files and running programs" : "Files only"}
                        </p>
                        {m.ram > 0 && (
                            <p>
                                {m.cpus} vCPU · {m.mem} MiB of guest memory
                            </p>
                        )}
                        <p>Link expires {new Date(m.expires * 1000).toLocaleString()}.</p>
                        <p>Start an independent copy in this browser. Only open snapshots from people you trust.</p>
                        {busy ? (
                            <Transfer label="Restoring changes" done={done} total={m.gzipBytes ?? m.disk + m.ram} />
                        ) : (
                            <button onClick={restore}>Start my copy</button>
                        )}
                    </>
                ) : (
                    !error && <p>Loading snapshot…</p>
                )}
                {error && <p role="alert">{error}</p>}
            </section>
        </main>
    );
}
