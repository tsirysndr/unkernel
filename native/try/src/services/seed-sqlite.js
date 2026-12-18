// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Executed in Studio's Node container or Gateway's Bun container.
import { readFileSync } from "node:fs";

const gateway = typeof Bun !== "undefined";
if (!gateway && readFileSync("/studio/url", "utf8").trim() !== "file:///studio/sandbox.db") process.exit(0);
const Database = gateway ? (await import("bun:sqlite")).Database : (await import("node:sqlite")).DatabaseSync;
const db = new Database(gateway ? "/app/sandbox.db" : "/studio/sandbox.db");
try {
    db.exec("PRAGMA foreign_keys=ON; CREATE TABLE IF NOT EXISTS _unkernel_demo (version INTEGER PRIMARY KEY)");
    if (!db.prepare("SELECT version FROM _unkernel_demo WHERE version=1").get()) db.exec(readFileSync(0, "utf8"));
} finally {
    db.close();
}
