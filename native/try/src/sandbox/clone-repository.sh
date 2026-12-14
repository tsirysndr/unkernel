# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
remote=$1
name=$2
root="$HOME/repos"
state="$HOME/.local/share/unkernel-clone-launcher"
dest="$root/$name"
mkdir -p "$root" "$state"
if [ -f "$state/remote" ]; then
    [ "$(cat "$state/remote")" = "$remote" ] || { echo "This sandbox belongs to another repository" >&2; exit 1; }
    [ ! -d "$dest/.git" ] || exit 0
elif [ "$3" != new ]; then
    echo "Open the repository in a fresh sandbox" >&2
    exit 1
fi
[ ! -e "$dest" ] && [ ! -L "$dest" ] || { echo "Repository destination already exists" >&2; exit 1; }
printf '%s\n' "$remote" > "$state/remote.tmp"
mv "$state/remote.tmp" "$state/remote"
export HOME="$state/anonymous" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
mkdir -p "$HOME"
cd "$HOME"
tmp=$(mktemp -d "$root/.clone.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
(cd "$tmp" && TERM=dumb git clone --progress -- "$remote" "$name")
mv -T "$tmp/$name" "$dest"
