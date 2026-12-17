// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import { test } from "node:test";
import { directoryFs } from "../src/folders/directory-fs.ts";

test("touch times agree across guest paths and descriptors until the host file changes", async () => {
    let lastModified = 1000;
    const file = { kind: "file", getFile: async () => ({ size: 5, lastModified }) };
    const root = { getFileHandle: async () => file, resolve: async () => ["sample"] };
    const fs = directoryFs(root, true);
    const opened = await fs.open("/sample", { read: true, write: true });
    await opened.setattr({ mtimeMs: 2000 });
    await fs.setattr("/sample", { atimeMs: 3000 });
    const attrs = await opened.getattr();
    assert.equal(attrs.atimeMs, 3000);
    assert.equal(attrs.mtimeMs, 2000);
    assert.deepEqual(await fs.getattr("/sample"), attrs);
    lastModified = 4000;
    assert.equal((await opened.getattr()).mtimeMs, 4000);
    await assert.rejects(async () => directoryFs(root, false).setattr("/sample", { mtimeMs: 5000 }), { code: "EROFS" });
});
