#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Stage Brew and its ARM64 Portable Ruby in the standard Linux bottle prefix.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"
dest=${1:?image root required}
tag=7.0.20
commit=80d61bb6f2b3fcd63005e14c4bd5752ca7a81cf1
ruby_version=4.0.10
ruby_digest=629b9568a047bffa15ae7ea15544cdbcd2ac63ea136af71777de39fc68dd5598
prefix="$dest/home/linuxbrew/.linuxbrew"
repo="$prefix/Homebrew"
cache="$vendor/downloads/portable-ruby-$ruby_version.arm64_linux.bottle.tar.gz"
url="https://ghcr.io/v2/homebrew/core/portable-ruby/blobs/sha256:$ruby_digest"
mkdir -p "$prefix/bin" "$prefix/Cellar" "$dest/usr/local/bin"
git -c advice.detachedHead=false -c core.autocrlf=false clone --quiet --depth=1 --branch "$tag" --single-branch https://github.com/Homebrew/brew.git "$repo"
[[ $(git -C "$repo" rev-parse HEAD) == "$commit" ]]
git -C "$repo" config remote.origin.fetch '+refs/heads/*:refs/remotes/origin/*'
[[ $(cat "$repo/Library/Homebrew/vendor/portable-ruby-version") == "$ruby_version" ]]
grep -Fxq "ruby_SHA=$ruby_digest" "$repo/Library/Homebrew/vendor/portable-ruby-arm64-linux"
mkdir -p "$(dirname "$cache")"
if ! { [[ -f $cache ]] && [[ $(sha256sum "$cache" | cut -d " " -f 1) == "$ruby_digest" ]]; }; then
    tmp=$(mktemp "$cache.XXXXXXXX")
    trap 'rm -f "$tmp"' EXIT
    token=$(curl -fsSL 'https://ghcr.io/token?service=ghcr.io&scope=repository:homebrew/core/portable-ruby:pull' |
        python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
    curl --fail --silent --show-error --location --retry 3 --oauth2-bearer "$token" "$url" -o "$tmp"
    [[ $(sha256sum "$tmp" | cut -d " " -f 1) == "$ruby_digest" ]]
    mv -f "$tmp" "$cache"
fi
vendor_dir="$repo/Library/Homebrew/vendor"
tar -xzf "$cache" -C "$vendor_dir" --no-same-owner
test -x "$vendor_dir/portable-ruby/$ruby_version/bin/ruby"
ln -s "$ruby_version" "$vendor_dir/portable-ruby/current"
ln -s ../Homebrew/bin/brew "$prefix/bin/brew"
cat > "$dest/usr/local/bin/brew" <<'SH'
#!/bin/sh
exec /home/linuxbrew/.linuxbrew/bin/brew "$@"
SH
chmod 755 "$dest/usr/local/bin/brew"
# Ubuntu's console tools already provide a Git wrapper outside /usr/bin.
if [[ ! -x $dest/usr/bin/git && -x $dest/usr/local/bin/git ]]; then
    mkdir -p "$prefix/etc/homebrew"
    printf '%s\n' 'HOMEBREW_GIT_PATH=/usr/local/bin/git' > "$prefix/etc/homebrew/brew.env"
fi
mkdir -p "$dest/etc/profile.d"
install -m 644 "$(dirname "$0")/homebrew-profile.sh" "$dest/etc/profile.d/kw-homebrew.sh"
