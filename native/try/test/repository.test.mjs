// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import test from "node:test";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { openPublicRepository } from "../src/sandbox/repository.ts";

test("reject untrusted hosts and malformed repository paths before guest execution", async () => {
    const vm = { exec: () => assert.fail("unexpected guest command") };
    for (const path of ["gitlab.evil.example/org/repo", "git.sr.ht/missing-tilde/repo", "codeberg.org/a/b/c", "example.com/org/repo", "github.com@localhost/org/repo", "github.com/org/../repo",
        "github.com/org/repo?token=123", "gitlab.com/../../repo", "tangled.org/org/name;touch"]) {
        await assert.rejects(openPublicRepository(vm, path, true, "clone"), /Unsupported public repository/);
    }
});

test("pass canonical clone URLs as guest user arguments, preserving nested GitLab groups", async () => {
    for (const [slug, remote] of [
        ["git.sr.ht/~example/project", "https://git.sr.ht/~example/project"],
        ["codeberg.org/example/project", "https://codeberg.org/example/project.git"],
        ["invent.kde.org/group/subgroup/project", "https://invent.kde.org/group/subgroup/project.git"],
        ["github.com/example/project", "https://github.com/example/project.git"],
        ["gitlab.com/group/subgroup/project", "https://gitlab.com/group/subgroup/project.git"],
        ["tangled.org/example.com/project", "https://tangled.org/example.com/project"],
    ]) {
        const vm = { exec: async (program, args, options) => {
            assert.equal(program, "/bin/sh");
            assert.deepEqual(args.slice(-3), [remote, "project", "resume"]);
            assert.equal(options.user, "user");
            return { exitCode: 0 };
        }};
        assert.equal(await openPublicRepository(vm, slug, false, "mount"), "/home/user/repos/project");
    }
});

test("stream Git progress before clone completes and preserve carriage returns", async () => {
    let stream, finish;
    const session = {
        output: new ReadableStream({ start(controller) { stream = controller; } }),
        ended: new Promise(resolve => { finish = resolve; }),
        close: async () => {},
    };
    const { promise: firstWrite, resolve: observe } = Promise.withResolvers();
    const setup = openPublicRepository({ spawn: async () => session }, "github.com/example/project", true, "clone", observe);
    stream.enqueue(new TextEncoder().encode("Receiving objects: 42%\r"));
    assert.equal(await firstWrite, "Receiving objects: 42%\r");
    stream.close();
    finish({ type: "exit", code: 0 });
    assert.equal(await setup, "/home/user/repos/project");
});

test("repository history merges prior sandbox links with recent successful checkouts", async () => {
    const { rememberRepository, repositoryHistory } = await import("../src/sandbox/repository-history.ts");
    const values = {
        "kw.try.lineage.old": JSON.stringify({search:"?repo=github.com/org/app&distro=debian", created:1}),
        "kw.try.lineage.bad": JSON.stringify({search:"?repo=evil.example/org/app", created:1}),
    };
    Object.defineProperties(values, {
        getItem: {value: key => values[key] ?? null},
        setItem: {value: (key, value) => { values[key] = value; }},
    });
    globalThis.localStorage = values;
    try {
        assert.equal(repositoryHistory()[0].slug, "github.com/org/app");
        const visit = {slug:"github.com/org/app", distro:"nixos", mode:"clone", time:10};
        rememberRepository(visit);
        assert.deepEqual(repositoryHistory(), [visit]);
        const link = "a".repeat(32), other = "b".repeat(32);
        values["kw.try.lineage.first"] = JSON.stringify({ link, name: "blue-fox", search: "?repo=github.com/org/app&repoMode=clone", created: 2 });
        rememberRepository({ ...visit, link: other, name: "amber-fox", time: 11 });
        assert.deepEqual(repositoryHistory().map(r => r.link), [other, link]);
        values["kw.try.lineage.second"] = JSON.stringify({ link: other, deletion: "done" });
        assert.deepEqual(repositoryHistory().map(r => r.link), [link]);
    } finally { delete globalThis.localStorage; }
});

test("resume a legacy checkout only with picker authorization and a matching origin", t => {
    const home = mkdtempSync(join(tmpdir(), "try-history-"));
    t.after(() => rmSync(home, { recursive: true, force: true }));
    const dest = join(home, "repos", "demo");
    mkdirSync(dest, { recursive: true });
    const remote = "https://github.com/example/demo.git";
    assert.equal(spawnSync("git", ["init", "-q", dest]).status, 0);
    assert.equal(spawnSync("git", ["-C", dest, "remote", "add", "origin", remote]).status, 0);
    writeFileSync(join(dest, "notes"), "local edits");
    const script = fileURLToPath(new URL("../src/sandbox/clone-repository.sh", import.meta.url));
    const open = (url, permission) => spawnSync("sh", [script, url, "demo", permission], {
        env: { ...process.env, HOME: home }, encoding: "utf8",
    });
    assert.match(open(remote, "resume").stderr, /fresh sandbox/);
    assert.match(open("https://github.com/other/demo.git", "new").stderr, /already exists/);
    assert.equal(open(remote, "new").status, 0);
    assert.equal(open(remote, "resume").status, 0);
    assert.equal(readFileSync(join(dest, "notes"), "utf8"), "local edits");
});
