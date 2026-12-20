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
# A legacy checkout can predate the launcher marker. Reuse its files only
# when the local origin matches the requested public repository.
existing=false
if [ -e "$dest" ] || [ -L "$dest" ]; then
    if [ ! -L "$dest" ] && [ -d "$dest/.git" ] && [ ! -L "$dest/.git" ] &&
       [ "$(git config --no-includes --file "$dest/.git/config" --get remote.origin.url)" = "$remote" ]; then
        existing=true
    else
        echo "Repository destination already exists" >&2
        exit 1
    fi
fi
printf '%s\n' "$remote" > "$state/remote.tmp"
mv "$state/remote.tmp" "$state/remote"
if [ "$existing" = true ]; then exit 0; fi
export HOME="$state/anonymous" GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
mkdir -p "$HOME"
cd "$HOME"
tmp=$(mktemp -d "$root/.clone.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
(cd "$tmp" && TERM=dumb git clone --progress -- "$remote" "$name")
mv -T "$tmp/$name" "$dest"
