// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Executed with Bun inside the selected Gateway container. Credentials arrive
// on stdin, never in Docker's argv, logs, or the page URL.
const input = await Bun.stdin.text();
const newline = input.indexOf("\n");
const passcode = input.slice(0, newline);
const { name, url } = JSON.parse(input.slice(newline + 1));
let cookie;
async function rpc(type, data) {
    const response = await fetch("http://127.0.0.1:4983/", {
        method: "POST", headers: { "content-type": "application/json", ...(cookie && { cookie }) },
        body: JSON.stringify({ type, data }),
    });
    const result = await response.json();
    if (!response.ok || !result.success) throw Error("Gateway rejected " + type);
    cookie = response.headers.get("set-cookie")?.split(";")[0] || cookie;
    return result.data;
}
await rpc("login", { passcode });
const slots = await rpc("connections:get-all");
const dialect = name === "Sandbox demo" ? "sqlite" : name === "PostgreSQL" ? "postgresql" : "mysql";
async function register() {
    let label = name;
    for (let i = 1; ; i++) {
        const existing = slots.find(slot => slot.name === label);
        if (!existing) {
            const created = await rpc("connections:add", { name: label, dialect, credentials: { url } });
            return created.id;
        }
        const saved = await rpc("connections:get-by-id", existing.id);
        if (saved.dialect === dialect && saved.credentials.url === url) return existing.id;
        label = i === 1 ? name + " (sandbox)" : name + " (sandbox " + i + ")";
    }
}
const id = await register();
await rpc("connections:query", { connection: id, sql: "SELECT 1", options: { method: "all" } });
