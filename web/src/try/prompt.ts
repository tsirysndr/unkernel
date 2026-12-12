// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The sandbox prompt in try mode: the guest's shells show the purple
// "user@sandbox" prompt the sandbox images have. The Debian image only has
// /etc/profile.d/kw-prompt.sh, so once the guest runs (before any terminal
// is spawned, the gateway's and the desktop's: machine.ts attach(), boot.ts)
// one root command writes PROMPT_FILE, named "zz-" so it sorts after
// kw-prompt.sh; mode 0644. The overlay root is writable, so it persists on
// the data disk; writing it again each boot is idempotent. Every terminal
// is the default user's login shell (kwtty: `user`, uid 1000, on the distro
// images), so /etc/profile.d applies.
import type { KernelHandle } from "../sdk.ts";

export const PROMPT_FILE = "/etc/profile.d/zz-unkernel-prompt.sh";
/** The file's content, as the sandbox images set it. */
export const PROMPT_SH = "PS1='\\[\\e[38;2;123;110;248m\\]\\u@sandbox\\[\\e[0m\\]:\\w\\$ '\n";

/** Writes the file from stdin (no quoting of the content in the script), then puts it in place. */
const SCRIPT = ['f="$1"', "umask 022", 'cat > "$f.tmp" && chmod 0644 "$f.tmp" && mv -f "$f.tmp" "$f"'].join("\n");

/** How long to wait for the guest's kwtty and the command (the guest may still boot). */
const TIMEOUT_MS = 120_000;

/**
 * Install the prompt file as root; resolves either way (a failure, such as
 * a guest without /etc/profile.d, is logged: the shells keep their prompt).
 */
export async function installPrompt(vm: KernelHandle, log: (m: string) => void): Promise<void> {
	try {
		const r = await vm.exec("/bin/sh", ["-c", SCRIPT, "kw-prompt", PROMPT_FILE], { user: "root", input: PROMPT_SH, timeout: TIMEOUT_MS, signal: AbortSignal.timeout(TIMEOUT_MS) });
		if (r.exitCode !== 0) log(`[try] prompt: writing ${PROMPT_FILE} failed (exit ${r.exitCode ?? "signal"}): ${r.stderr.trim()}`);
		else log(`[try] prompt: ${PROMPT_FILE} written`);
	} catch (e) {
		log(`[try] prompt: ${(e as Error)?.message ?? e}`);
	}
}
