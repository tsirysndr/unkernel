#!/bin/sh
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
set -eu
distro=$1
/src/guest/tools/install-vcs-tools.sh / x86_64 /var/cache/unkernel-coding-agents/vcs
/src/guest/tools/install-agent-tools.sh / x86_64
agents_platform=glibc
if [ "$distro" = alpine ]; then agents_platform=musl; fi
/src/guest/tools/install-coding-agents.sh / x86_64 "$agents_platform" /var/cache/unkernel-coding-agents

bin=/usr/local/bin
mkdir -p "$bin" /etc/profile.d /usr/local/libexec /usr/local/share
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
fetch() {
    printf 'Downloading %s\n' "${1##*/}"
    curl -fLsS --connect-timeout 15 --max-time 120 --retry 3 "$1" -o "$2"
}
unpack_bin() {
    fetch "$1" tool.tar.gz
    tar -xzOf tool.tar.gz "$2" > "$bin/$3"
    chmod 755 "$bin/$3"
}
github=https://github.com
rust=x86_64-unknown-linux-musl
unpack_bin "$github/atuinsh/atuin/releases/download/v18.26.0/atuin-$rust.tar.gz" "atuin-$rust/atuin" atuin
unpack_bin "$github/ajeetdsouza/zoxide/releases/download/v0.11.0/zoxide-0.11.0-$rust.tar.gz" zoxide zoxide
unpack_bin "$github/eza-community/eza/releases/download/v0.23.5/eza_$rust.tar.gz" ./eza eza
unpack_bin "$github/astral-sh/uv/releases/download/0.13.13/uv-$rust.tar.gz" "uv-$rust/uv" uv
ln -s uv "$bin/uvx"
unpack_bin "$github/cli/cli/releases/download/v2.106.1/gh_2.106.1_linux_amd64.tar.gz" gh_2.106.1_linux_amd64/bin/gh gh
unpack_bin "$github/jdx/mise/releases/download/v2026.12.3/mise-v2026.12.3-linux-x64-musl.tar.gz" mise/bin/mise mise
unpack_bin "$github/herder-sh/herder/releases/download/v0.27.3/herder-0.27.3-$rust.tar.gz" "herder-0.27.3-$rust/herder" herder
unpack_bin https://releases.herdr.dev/core/0.1.23/herdr-core-linux-x86_64.tar.gz herdr-core herdr-core
ln -s herdr-core "$bin/hc"
fetch "$github/herdrdev/herdr/releases/download/v0.9.5/herdr-linux-x86_64" "$bin/herdr"
suffix=
if [ "$distro" = alpine ]; then suffix=-musl; fi
unpack_bin "https://blob.superlogical.com/download/rex/stable/fd6318a2a8b1aeb29f554dc25d55aaaa8febbdb0/rex-linux-amd64$suffix.tar.gz" rex rex
fetch "$github/oven-sh/bun/releases/download/bun-v1.4.5/bun-linux-x64$suffix.zip" bun.zip
if command -v unzip >/dev/null 2>&1; then
    unzip -p bun.zip "bun-linux-x64$suffix/bun" > "$bin/bun"
else
    /src/busybox unzip -p bun.zip "bun-linux-x64$suffix/bun" > "$bin/bun"
fi
ln -s bun "$bin/bunx"
fetch https://raw.githubusercontent.com/dylanaraps/neofetch/7.1.0/neofetch "$bin/neofetch"
chmod 755 "$bin/bun" "$bin/herdr" "$bin/neofetch"
if [ "$distro" = slackware ] || [ "$distro" = gentoo ]; then
    unpack_bin "$github/junegunn/fzf/releases/download/v0.67.0/fzf-0.67.0-linux_amd64.tar.gz" fzf fzf
    unpack_bin "$github/BurntSushi/ripgrep/releases/download/15.1.0/ripgrep-15.1.0-x86_64-unknown-linux-musl.tar.gz" \
        ripgrep-15.1.0-x86_64-unknown-linux-musl/rg rg
    fetch "$github/jonas/tig/releases/download/tig-2.6.1/tig-2.6.1.tar.gz" tig.tar.gz
    tar xzf tig.tar.gz
    if [ "$distro" = slackware ]; then
        install -m 755 /src/ld-musl-x86_64.so.1 /lib/ld-musl-x86_64.so.1
        install -m 755 /src/make "$bin/make"
        ncurses_libs=$(ncursesw6-config --libs 2>/dev/null || printf '%s\n' -lncursesw)
        "$bin/make" -C tig-2.6.1 -j2 src/tig TIG_NCURSES="$ncurses_libs" TIG_CPPFLAGS=-DHAVE_CURSES_H
    else
        (cd tig-2.6.1; ./configure && make -j2 src/tig)
    fi
    install -m 755 tig-2.6.1/src/tig "$bin/tig"
    fetch https://download.docker.com/linux/static/stable/x86_64/docker-29.1.3.tgz docker.tgz
    tar xzf docker.tgz --strip-components=1 -C "$bin"
fi
if [ "$distro" = gentoo ]; then
    fetch "$github/aristocratos/btop/releases/download/v1.4.6/btop-x86_64-unknown-linux-musl.tbz" btop.tbz
    tar xjOf btop.tbz ./btop/bin/btop > "$bin/btop"
    chmod 755 "$bin/btop"
fi
if [ "$distro" = slackware ] || [ "$distro" = gentoo ]; then
    install -m 755 /src/busybox "$bin/busybox"
fi

# The package managers already installed git, Perl and tmux for this architecture.
bash /src/guest/tools/install-console-tools.sh / debian /root /etc/skel
install -m 755 /src/guest/lib/console-shell-tools.sh /etc/profile.d/unkernel-shell-tools.sh
install -m 755 /src/guest/lib/console-neofetch.sh /etc/profile.d/unkernel-neofetch.sh
install -m 755 /src/guest/lib/eza-alias.sh /etc/profile.d/unkernel-eza.sh
printf '%s\n' 'export REX_RUNTIME_DIR=/run/rex' > /etc/profile.d/unkernel-rex.sh
chmod 755 /etc/profile.d/unkernel-rex.sh
install -m 755 /src/init.sh /usr/local/libexec/unkernel-vm-init
sed -i '/^root:/s|:[^:]*$|:/bin/bash|' /etc/passwd
# These images run without systemd-resolved. Use the VM's DNS forwarder for
# normal libc lookups, including private sandbox names.
if [ -f /etc/nsswitch.conf ]; then
    sed -i 's/^hosts[[:space:]]*:.*$/hosts: files dns/' /etc/nsswitch.conf
fi

if [ "$distro" = debian ] || [ "$distro" = ubuntu ]; then
    prefix=/home/linuxbrew/.linuxbrew
    useradd -m -s /bin/bash linuxbrew
    mkdir -p "$prefix/bin"
    git -c advice.detachedHead=false clone --depth=1 --branch 7.0.20 https://github.com/Homebrew/brew.git "$prefix/Homebrew"
    test "$(git -C "$prefix/Homebrew" rev-parse HEAD)" = 80d61bb6f2b3fcd63005e14c4bd5752ca7a81cf1
    ruby_dir="$prefix/Homebrew/Library/Homebrew/vendor"
    ruby_digest=$(sed -n 's/^ruby_SHA=//p' "$ruby_dir/portable-ruby-x86_64-linux")
    token=$(curl -fsSL 'https://ghcr.io/token?service=ghcr.io&scope=repository:homebrew/core/portable-ruby:pull' | python3 -c 'import json,sys; print(json.load(sys.stdin)["token"])')
    curl -fLsS --retry 3 --oauth2-bearer "$token" "https://ghcr.io/v2/homebrew/core/portable-ruby/blobs/sha256:$ruby_digest" -o ruby.tar.gz
    printf '%s  ruby.tar.gz\n' "$ruby_digest" | sha256sum -c -
    tar xzf ruby.tar.gz -C "$ruby_dir"
    ln -s 4.0.10 "$ruby_dir/portable-ruby/current"
    ln -s ../Homebrew/bin/brew "$prefix/bin/brew"
    cat > "$bin/brew" <<'SH'
#!/bin/sh
exec /home/linuxbrew/.linuxbrew/bin/brew "$@"
SH
    chmod 755 "$bin/brew"
    chown -R linuxbrew:linuxbrew /home/linuxbrew
fi
