// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import test from "node:test";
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
