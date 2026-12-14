// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { installPrompt } from "../src/sandbox/prompt.ts";

test("Gentoo's exec handoff prints one banner per login on old and new images", async () => {
    const dir = mkdtempSync(join(tmpdir(), "try-banner-"));
    const banner = join(dir, "kw-neofetch.sh");
    const count = join(dir, "banners");
    const fetch = join(dir, "neofetch");
    writeFileSync(fetch, '#!/bin/sh\necho banner >> "$BANNER_COUNT"\n', { mode: 0o755 });
    const current = readFileSync(new URL("../../../guest/lib/console-neofetch.sh", import.meta.url), "utf8")
        .replace("/usr/local/bin/neofetch /usr/pkg/bin/neofetch", '"$TEST_FETCH"');
    const legacy = 'case $- in *i*) [ ! -t 1 ] || "$TEST_FETCH";; esac\n';
    const previouslyPatched = 'case $- in *i*) [ -z "${_kw_neofetch-}" ] || return 0; _kw_neofetch=1;; esac\n' + legacy;
    const vm = {
        async exec(file, args, options) {
            if (options.user === "root") {
                execFileSync(file, [...args.slice(0, -1), join(dir, "kw-prompt.sh")], { input: options.input });
            }
            return { exitCode: 0, stdout: "", stderr: "" };
        },
    };
    try {
        for (const profile of [legacy, previouslyPatched, current]) {
            writeFileSync(banner, profile);
            await installPrompt(vm, (message) => assert.match(message, /written$/));
            const installed = readFileSync(banner, "utf8");
            await installPrompt(vm, () => {});
            assert.equal(readFileSync(banner, "utf8"), installed);
            writeFileSync(count, "");
            execFileSync("python3", ["-c", `
import os, pty, shlex, subprocess
master, slave = pty.openpty()
shell = ['bash', '--noprofile', '--norc', '-ic']
second = '. "$PROFILE"; . "$PROFILE"'
first = '. "$PROFILE"; exec bash --noprofile --norc -ic ' + shlex.quote(second)
for suppressed in [False, False, True]:
    env = os.environ.copy()
    if suppressed: env['_kw_neofetch'] = '1'
    subprocess.run(shell + [first], env=env, stdin=slave, stdout=slave, stderr=slave, check=True)
os.close(slave)
os.close(master)
`], {
                env: { ...process.env, TEST_FETCH: fetch, PROFILE: banner, BANNER_COUNT: count },
            });
            assert.equal(readFileSync(count, "utf8"), "banner\nbanner\n");
        }
    } finally {
        rmSync(dir, { recursive: true, force: true });
    }
});
