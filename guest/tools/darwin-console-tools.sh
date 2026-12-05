#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Like the XNU root image, these binaries are copied from its building Mac.
set -euo pipefail
dest=${1:?image root required}
bin=$dest/usr/local/bin
mkdir -p "$bin" "$dest/usr/local/libexec/apple-git" "$dest/usr/local/share"
developer_bin=$(dirname "$(xcrun --find git)")
cp "$developer_bin/git" "$dest/usr/local/libexec/apple-git/git"
mkdir -p "$dest/usr/local/libexec/git-core" "$dest/usr/local/share/git-core"
cp -RP "$developer_bin/../libexec/git-core/." "$dest/usr/local/libexec/git-core/"
for helper in "$dest/usr/local/libexec/git-core/"*; do
    if [[ -L $helper && $(readlink "$helper") == ../../bin/git ]]; then
        ln -sf ../apple-git/git "$helper"
    fi
done
cp -RP "$developer_bin/../share/git-core/." "$dest/usr/local/share/git-core/"
cat > "$bin/git" <<'EOF'
#!/bin/sh
export GIT_EXEC_PATH="${GIT_EXEC_PATH:-/usr/local/libexec/git-core}"
export GIT_TEMPLATE_DIR="${GIT_TEMPLATE_DIR:-/usr/local/share/git-core/templates}"
exec /usr/local/libexec/apple-git/git "$@"
EOF
chmod 755 "$bin/git"
for helper in git-upload-pack git-upload-archive git-receive-pack; do
    # These select their builtin by argv[0], including for an SSH clone.
    ln -sf ../libexec/apple-git/git "$bin/$helper"
done
# Copy the Homebrew executables and only their non-system runtime libraries.
# Keep each library's install name so the Mach-O signatures remain valid.
python3 - "$dest" <<'PY'
from pathlib import Path
import shutil
import subprocess
import sys
dest = Path(sys.argv[1])
pending = []
for name in ("tig", "tmux"):
    source = Path("/opt/homebrew/bin") / name
    if not source.is_file():
        sys.exit(f"XNU requires {source} on the build Mac (brew install tig tmux)")
    pending.append((source, dest / "usr/local/bin" / name))
seen = set()
while pending:
    src, dst = pending.pop()
    if dst in seen:
        continue
    seen.add(dst)
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.unlink(missing_ok=True)
    shutil.copy2(src, dst)
    for line in subprocess.check_output(["otool", "-arch", "arm64", "-L", src], text=True).splitlines()[1:]:
        library = line.strip().split(" (compatibility version")[0]
        if library.startswith("/opt/homebrew/"):
            pending.append((Path(library), dest / library.lstrip("/")))
PY
