// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import test from "node:test";
import { openPublicRepository } from "../src/sandbox/repository.ts";

test("reject untrusted hosts and malformed repository paths before guest execution", async () => {
    const vm = { exec: () => assert.fail("unexpected guest command") };
    for (const path of ["example.com/org/repo", "github.com@localhost/org/repo", "github.com/org/../repo",
        "github.com/org/repo?token=123", "gitlab.com/../../repo", "tangled.org/org/name;touch"]) {
        await assert.rejects(openPublicRepository(vm, path, true, "clone"), /Unsupported public repository/);
    }
});

test("pass canonical clone URLs as guest user arguments, preserving nested GitLab groups", async () => {
    for (const [slug, remote] of [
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
