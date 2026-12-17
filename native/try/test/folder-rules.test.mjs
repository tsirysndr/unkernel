// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import { test } from "node:test";
import { MemoryFs } from "../../../js/core/memfs.ts";
import { applyFolderRules, folderRules } from "../src/folders/folder-rules.ts";

test("ignore rules filter listings, walks and mutations, including anchored patterns and exceptions", async () => {
    const host = new MemoryFs({ project: { private: { secret: "local" }, "file.tmp": "temp", "keep.tmp": "keep" } });
    const fs = applyFolderRules(host, folderRules("/project/private/\n*.tmp\n!keep.tmp"), "/guest");
    assert.deepEqual((await fs.readdir("/project")).map(e => e.name), ["keep.tmp"]);
    for (const op of [
        () => fs.getattr("/project/private"), () => fs.readdir("/project/private"),
        () => fs.open("/project/private/secret", { read: true }), () => fs.create("/project/file.tmp", 0o644),
        () => fs.remove("/project/private/secret", false), () => fs.rename("/project", "/renamed"),
    ]) await assert.rejects(async () => op(), { code: "ENOENT" });
    assert.equal((await host.getattr("/project/private/secret")).size, 5);
});

test("redirects mask the host entry and synthesize a link even if the host directory is absent", async () => {
    const host = new MemoryFs({ node_modules: { saved: "host" } });
    const fs = applyFolderRules(host, folderRules("node_modules/\n:local /node_modules/\n:local /build/"), "/guest");
    assert.deepEqual((await fs.readdir("/")).map(({ name, type }) => [name, type]), [["node_modules", "symlink"], ["build", "symlink"]]);
    assert.equal(fs.readlink("/node_modules"), "/guest/node_modules");
    assert.equal((await fs.getattr("/build")).type, "symlink");
    await assert.rejects(() => fs.getattr("/BUILD/file"), { code: "EBUSY" });
    await assert.rejects(() => fs.remove("/build", true), { code: "EBUSY" });
    await assert.rejects(() => fs.open("/.unkernelignore", { write: true }), { code: "EROFS" });
});

test("invalid or unreachable redirect paths fail before mounting", () => {
    for (const rule of [":local ../bad", ":local /one/../two", ":local /**/cache", ":local /", "foo/\n:local /foo/bar", ":local /Foo\n:local /foo/bar"])
        assert.throws(() => folderRules(rule), /unkernelignore/);
});
