// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

// Executed in the browser before Gateway rehydrates its persisted selection.
// A forwarded localhost port can serve a different sandbox on each visit.
async function restoreSelection() {
    try {
        const key = "drizzle-gate";
        const saved = JSON.parse(localStorage.getItem(key));
        const id = saved?.state?.currentConnection?.id;
        if (!id) return;
        let valid = false;
        try {
            const response = await fetch("/", {
                method: "POST", headers: { "content-type": "application/json" },
                body: JSON.stringify({ type: "connections:get-all" }), signal: AbortSignal.timeout(5000),
            });
            if (response.ok) {
                const result = await response.json();
                valid = result.success && result.data.some(connection => connection.id === id);
            }
        } finally {
            if (!valid) {
                saved.state.currentConnection = null;
                localStorage.setItem(key, JSON.stringify(saved));
            }
        }
    } catch { /* Storage can be unavailable. Continue to Gateway's login. */ }
}

const bootstrap = `await (${restoreSelection.toString()})(); await import("/unkernel-drizzle-ui.js");`;
const serve = Bun.serve.bind(Bun);
Bun.serve = options => serve({
    ...options,
    hostname: "127.0.0.1",
    fetch(request, server) {
        const url = new URL(request.url);
        if (request.method === "HEAD" && url.pathname === "/unkernel-drizzle-bootstrap") return new Response(null, { status: 204 });
        if (request.method === "GET" && url.pathname === "/index.js")
            return new Response(bootstrap, { headers: { "content-type": "text/javascript", "cache-control": "no-store" } });
        if (request.method === "GET" && url.pathname === "/unkernel-drizzle-ui.js") {
            url.pathname = "/index.js";
            request = new Request(url, request);
        }
        return options.fetch(request, server);
    },
});
