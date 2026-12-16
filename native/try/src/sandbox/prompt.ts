// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Set the default prompt before the first shell opens. Bash can reset
// PS1 in a login profile or .bashrc after reading /etc/profile.d.
import type { KernelHandle } from "../../../../js/core/index.ts";

const suggestionsUrl = new URL("./bash-autosuggestions-aarch64.so", import.meta.url);

export const PROMPT_FILE = "/etc/profile.d/kw-zz-unkernel-prompt.sh";
/** The prompt and the local history service for browser sandboxes. */
export const PROMPT_SH =
    "PS1='\\[\\e[38;2;123;110;248m\\]\\u@sandbox\\[\\e[0m\\]:\\w\\$ '\n" +
    'export ATUIN_DAEMON__ENABLED="${ATUIN_DAEMON__ENABLED:-true}"\n' +
    'export ATUIN_DAEMON__AUTOSTART="${ATUIN_DAEMON__AUTOSTART:-true}"\n';

// Write the system prompt from stdin without interpolating shell code.
// Older images run the Neofetch profile every time Bash sources it.
const SCRIPT = [
    "set -eu",
    'f="$1"',
    "umask 022",
    'mkdir -p "${f%/*}"',
    'tmp=$(mktemp "${f%/*}/.kw-profile.XXXXXX")',
    "trap 'rm -f \"$tmp\"' EXIT",
    'cat > "$tmp" && chmod 0644 "$tmp" && mv -f "$tmp" "$f"',
    'if [ -f /etc/profile.d/kw-zz-suggestions.sh ] && [ -r /etc/os-release ]; then',
    '  case "$(. /etc/os-release && printf %s "$ID")" in',
    '    gentoo|fedora|slackware) echo update-readline ;;',
    '  esac',
    'fi',
    'banner="${f%/*}/kw-neofetch.sh"',
    'if [ ! -f /etc/unkernel-extras.bash ] && [ -f "$banner" ] && ! grep -q _kw_neofetch_pid "$banner"; then',
    '  tmp=$(mktemp "${f%/*}/.kw-profile.XXXXXX")',
    "  cat > \"$tmp\" <<'KW_BANNER'",
    'case $- in *i*)',
    '    if [ -t 1 ]; then',
    '        [ -z "${_kw_neofetch-}" ] && [ "${_kw_neofetch_pid-}" != "$$" ] || return 0',
    '        export _kw_neofetch_pid=$$',
    '    fi',
    'esac',
    'KW_BANNER',
    '  cat "$banner" >> "$tmp" && chmod 0755 "$tmp" && mv -f "$tmp" "$banner"',
    "fi",
].join("\n");

// Upgrade the Readline plugin on existing browser disks before the first PTY opens.
const INSTALL_SUGGESTIONS = `set -eu
dir=/usr/local/lib/bash-autosuggestions
profile=/etc/profile.d/kw-zz-suggestions.sh
tmp=$(mktemp "$dir/.suggestions.XXXXXX")
trap 'rm -f "$tmp"' EXIT
cat > "$tmp"
if ! cmp -s "$tmp" "$dir/bash-autosuggestions.so"; then
    chmod 0755 "$tmp"
    mv -f "$tmp" "$dir/bash-autosuggestions.so"
fi
rm -f "$tmp"
# Earlier Try versions replaced the loader with a colon after the async setting.
if ! grep -q '^ *\\. /usr/local/lib/bash-autosuggestions/bash-autosuggestions.bash$' "$profile"; then
    tmp=$(mktemp /etc/profile.d/.kw-suggestions.XXXXXX)
    sed '/BASH_AUTOSUGGEST_USE_ASYNC/{n;s|^ *:$|            . /usr/local/lib/bash-autosuggestions/bash-autosuggestions.bash|;}' "$profile" > "$tmp"
    chmod 0755 "$tmp"
    mv -f "$tmp" "$profile"
fi`;

const INSTALL_SHELL_HOOK = [
    'marker="# Unkernel Try prompt"',
    'profile="$HOME/.bash_profile"',
    'for candidate in "$profile" "$HOME/.bash_login" "$HOME/.profile"; do',
    '  if [ -f "$candidate" ]; then profile="$candidate"; break; fi',
    "done",
    'for rc in "$HOME/.bashrc" "$profile"; do',
    '  if ! grep -qFx "$1" "$rc" 2>/dev/null; then',
    '    printf "\n%s\n%s\n" "$marker" "$1" >> "$rc" || exit 1',
    "  fi",
    "done",
].join("\n");

/** How long to wait for the guest's kwtty and the command (the guest may still boot). */
const TIMEOUT_MS = 120_000;

/** Apply the sandbox prompt to both login and non-login Bash shells. */
export async function installPrompt(vm: KernelHandle, log: (m: string) => void): Promise<void> {
    try {
        const result = await vm.exec("/bin/sh", ["-c", SCRIPT, "kw-prompt", PROMPT_FILE], {
            user: "root",
            input: PROMPT_SH,
            timeout: TIMEOUT_MS,
            signal: AbortSignal.timeout(TIMEOUT_MS),
        });
        if (result.exitCode !== 0)
            throw new Error(result.stderr.trim() || `system profile exited with ${result.exitCode}`);
        if (result.stdout.split(/\s+/).includes("update-readline")) {
            const plugin = await fetch(suggestionsUrl);
            if (!plugin.ok) throw new Error(`Readline download returned ${plugin.status}`);
            const update = await vm.exec("/bin/sh", ["-c", INSTALL_SUGGESTIONS], {
                user: "root",
                input: new Uint8Array(await plugin.arrayBuffer()),
                timeout: TIMEOUT_MS,
            });
            if (update.exitCode !== 0) throw new Error(update.stderr.trim() || "Readline update failed");
        }
        const hook = `case $- in *i*) . ${PROMPT_FILE} ;; esac`;
        const shell = await vm.exec("/bin/sh", ["-c", INSTALL_SHELL_HOOK, "kw-prompt", hook], {
            user: "user",
            timeout: TIMEOUT_MS,
            signal: AbortSignal.timeout(TIMEOUT_MS),
        });
        if (shell.exitCode !== 0) throw new Error(shell.stderr.trim() || `user profile exited with ${shell.exitCode}`);
        log(`[try] prompt: ${PROMPT_FILE} written`);
    } catch (e) {
        log(`[try] prompt: ${(e as Error)?.message ?? e}`);
    }
}
