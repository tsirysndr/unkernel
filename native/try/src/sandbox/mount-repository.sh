# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
remote=$1
name=$2
root="$HOME/repos"
state="$HOME/.local/share/unkernel-repo-launcher"
mkdir -p "$state" "$root"
export ARTIFACT_FS_ROOT="$state/artifact-fs"
# Use an isolated Git home, including for the daemon's later network reads.
export HOME="$state/anonymous" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
mkdir -p "$HOME"
cd "$HOME"
if [ -f "$state/remote" ]; then
    [ "$(cat "$state/remote")" = "$remote" ] || { echo "This sandbox belongs to a different repository" >&2; exit 1; }
elif [ "$3" != new ]; then
    echo "Open the repository in a fresh sandbox" >&2
    exit 1
else
    printf '%s\n' "$remote" > "$state/remote.tmp"
    mv "$state/remote.tmp" "$state/remote"
fi
if [ ! -f "$state/registered" ]; then
    refs=$(git ls-remote --symref "$remote" HEAD)
    ref=$(printf '%s\n' "$refs" | awk '$1 == "ref:" && $3 == "HEAD" {print $2; exit}')
    case "$ref" in refs/heads/*) ;; *) echo "No public default branch was found" >&2; exit 1 ;; esac
    artifact-fs add-repo --name "$name" --remote "$remote" --ref "$ref" --mount-root "$root" >&2
    printf '%s\n' "${ref#refs/heads/}" > "$state/branch"
    touch "$state/registered"
fi
mounted() { awk -v dest="$root/$name" '$5 == dest { found=1 } END { exit !found }' /proc/self/mountinfo; }
if ! mounted; then
    nohup artifact-fs daemon --root "$root" </dev/null >"$state/daemon.log" 2>&1 &
    daemon=$!
    for i in $(seq 1 60); do
        mounted && break
        kill -0 "$daemon" 2>/dev/null || { tail -c 500 "$state/daemon.log" >&2; exit 1; }
        sleep 1
    done
    mounted || { echo "ArtifactFS mount timed out" >&2; exit 1; }
fi
# Warm the first listing while Bash starts. Keep speculative work bounded
# to the mounted root and detach its streams from the launcher.
if [ ! -f /etc/debian_version ] && command -v eza >/dev/null 2>&1; then
    (cd "$root/$name" && exec timeout 15s eza -l .) </dev/null >/dev/null 2>&1 &
fi
