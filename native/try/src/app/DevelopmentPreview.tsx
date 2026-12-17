// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import manage from "../../environments/open-web.sh?raw";
import type { KernelHandle } from "../../../../js/core/index.ts";

// Project code is user-controlled. Render a static document in an opaque frame,
// with no URLs, forms, scripts, embedding, or access to the gateway origin.
function previewDocument(html: string) {
    const source = document.createElement("template");
    source.innerHTML = html;
    const target = document.createElement("div");
    const tags = new Set("main article section div span header footer h1 h2 h3 h4 p pre code ul ol li strong em br hr table tr th td".split(" "));
    function copy(node: Node, parent: Node) {
        if (node.nodeType === Node.TEXT_NODE) {
            parent.appendChild(document.createTextNode(node.textContent || ""));
        } else if (node instanceof Element && !["script", "style", "iframe", "template", "noscript", "svg", "title"].includes(node.localName)) {
            const next = tags.has(node.localName) ? document.createElement(node.localName) : document.createDocumentFragment();
            node.childNodes.forEach(child => copy(child, next));
            parent.appendChild(next);
        }
    }
    source.content.childNodes.forEach(node => copy(node, target));
    return '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'"><style>body{font:16px/1.55 system-ui;margin:2rem;color:#222}</style>' + target.innerHTML;
}

export function DevelopmentPreview({ vm, project }: { vm: KernelHandle | null; project: string }) {
    const dialog = useRef<HTMLDialogElement>(null);
    const current = useRef<AbortController | null>(null);
    const [operation, setOperation] = useState("");
    const [log, setLog] = useState("");
    async function control(action: "start" | "stop" | "restart" | "logs") {
        if (!vm || operation) return;
        setOperation(action);
        try {
            const result = await vm.exec("/bin/bash", ["-c", manage, "dev", project, action], {user: "user", timeout: 180000});
            if (result.exitCode) throw Error(result.stderr || result.stdout);
            if (action === "logs") setLog(result.stdout || "No server output yet.");
            else {
                setLog("");
                if (action === "stop") { current.current?.abort(); setPage(""); setStatus("Server stopped."); }
                else await refresh();
            }
        } catch (error) { setStatus(String(error)); }
        finally { setOperation(""); }
    }
    const [page, setPage] = useState("");
    const [status, setStatus] = useState("");
    useEffect(() => () => current.current?.abort(), [vm]);
    async function refresh() {
        if (!vm) return;
        current.current?.abort();
        const request = new AbortController();
        current.current = request;
        setStatus("Connecting to port 8000…");
        setPage("");
        try {
            const response = await vm.fetch("http://localhost:8000/", { signal: AbortSignal.any([request.signal, AbortSignal.timeout(20000)]) });
            const reader = response.body?.getReader();
            const decoder = new TextDecoder();
            let html = "", bytes = 0;
            if (reader) for (;;) {
                const {value, done} = await reader.read();
                if (done) break;
                bytes += value.length;
                if (bytes > 1024 * 1024) { await reader.cancel(); throw Error("Page exceeds the 1 MiB preview limit."); }
                html += decoder.decode(value, {stream: true});
            }
            if (!request.signal.aborted) {
                setPage(previewDocument(html + decoder.decode()));
                setStatus("HTTP " + response.status + " · localhost:8000");
            }
        } catch (error) {
            if (!request.signal.aborted) setStatus("Could not open the app. " + String(error));
        }
    }
    return <>
        <button type="button" disabled={!vm} onClick={() => { dialog.current?.showModal(); void refresh(); }}>Preview app</button>
        <dialog ref={dialog} className="branch-dialog" aria-label="App preview" onClose={() => current.current?.abort()}>
            <header><h2>App preview</h2><button aria-label="Close preview" onClick={() => dialog.current?.close()}>×</button></header>
            <div className="grid gap-3 p-4 whitespace-normal">
                <div className="flex flex-wrap gap-2">
                    {(["start", "stop", "restart", "logs"] as const).map(action =>
                        <button key={action} disabled={!!operation} onClick={() => void control(action)}>{action === "logs" ? "Server logs" : action[0]!.toUpperCase() + action.slice(1)}</button>)}
                </div>
                {log && <pre className="max-h-44 overflow-auto whitespace-pre-wrap">{log}</pre>}
                <span role="status">{status}</span>
                {page && <iframe title="Application response" sandbox="" srcDoc={page} className="w-full h-80 bg-white" />}
                <p>Use Forward port on port 8000 for interactive pages and assets.</p>
                <button type="button" onClick={() => void refresh()}>Reload preview</button>
            </div>
        </dialog>
    </>;
}
