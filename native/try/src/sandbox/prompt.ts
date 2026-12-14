// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Set the default prompt before the first shell opens. Bash can reset
// PS1 in a login profile or .bashrc after reading /etc/profile.d.
import type { KernelHandle } from "../../../../js/core/index.ts";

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
    // These images install a native Readline hook that can stall a browser PTY.
    // Retain Gentoo's Bash handoff and let the distro's other startup hooks run.
    'suggestions="${f%/*}/kw-zz-suggestions.sh"',
    'if [ -r /etc/os-release ] && [ -f "$suggestions" ]; then',
    '  case "$(. /etc/os-release && printf %s "$ID")" in',
    '    gentoo|fedora|slackware)',
    '      if grep -q "^[[:space:]]*\\. /usr/local/lib/bash-autosuggestions/bash-autosuggestions.bash$" "$suggestions"; then',
    '        tmp=$(mktemp "${f%/*}/.kw-readline.XXXXXX")',
    '        sed "s|^\\([[:space:]]*\\)\\. /usr/local/lib/bash-autosuggestions/bash-autosuggestions.bash$|\\1:|" "$suggestions" > "$tmp"',
    '        chmod 0755 "$tmp" && mv -f "$tmp" "$suggestions"',
    '      fi ;;',
    '  esac',
    'fi',
    'banner="${f%/*}/kw-neofetch.sh"',
    'if [ -f "$banner" ] && ! grep -q _kw_neofetch_pid "$banner"; then',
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
