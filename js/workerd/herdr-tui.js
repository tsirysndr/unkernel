// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { execSubprocess } from "../core/tty.ts";
import { herdrTuiArchive } from "./herdr-archive.js";

const launch = [
	'[ ! -x /usr/local/libexec/start-herdr ] || exit 0',
	'p=/usr/local/bin/herdr',
	'[ -x "$p" ] || p=$HOME/.local/bin/herdr',
	'[ -x "$p" ] || exit 10',
	'if [ -f "$p.LICENSE" ] && [ "$(wc -c <"$p")" -ne 27900752 ]; then exit 10; fi',
	'cd "$HOME" || exit 1',
	'logs=$HOME/.local/state/herdr',
	'mkdir -p "$logs" || exit 1',
	'/run/kw-lower/bin/busybox setsid "$p" server </dev/null >>"$logs/boot.log" 2>&1 &',
].join("\n");
const install = [
	'set -e',
	'bin=$HOME/.local/bin',
	'mkdir -p "$bin"',
	'tmp=$(mktemp -d "$bin/.herdr-tui.XXXXXXXX")',
	"trap 'rm -f -- \"$tmp/herdr\" \"$tmp/LICENSE\"; rmdir -- \"$tmp\"' EXIT",
	'tar -xz -C "$tmp" herdr LICENSE',
	'printf "%s  %s\\n" 17d7536f2da50859523680ef279dffcac8e4a235f4e46fe8da6c2ec44141897c "$tmp/herdr" | sha256sum -c - >/dev/null',
	'chmod 755 "$tmp/herdr"',
	'if { [ ! -e "$bin/herdr" ] && [ ! -L "$bin/herdr" ]; } || [ -f "$bin/herdr.LICENSE" ]; then',
	'    mv "$tmp/LICENSE" "$bin/herdr.LICENSE"',
	'    mv -f "$tmp/herdr" "$bin/herdr"',
	'    sync',
	'fi',
].join("\n");

export async function startHerdrTui(host) {
	// Images containing the guest init hook manage their own daemon.
	if (!herdrTuiArchive) return;
	const options = { timeout: 120000, signal: AbortSignal.timeout(180000), maxBuffer: 65536 };
	const run = (script, input) => execSubprocess(host, "/bin/sh", ["-c", script], { ...options, input });
	let result = await run(launch);
	if (result.exitCode === 10) {
		result = await run(install, Uint8Array.fromBase64(herdrTuiArchive));
		if (result.exitCode !== 0) throw new Error("Herdr TUI could not be installed");
		result = await run(launch);
	}
	if (result.exitCode !== 0) throw new Error("Herdr TUI boot command failed");
}
