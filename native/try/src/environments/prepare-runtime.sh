#!/bin/bash
# SPDX-License-Identifier: MIT
# Copyright (C) 2026 Tsiry Sandratraina
set -euo pipefail
language=$1 version=$2
shift 2
if [[ $language == php ]]; then
    checksum=$1
    shift
fi
project="$HOME/projects/$language"
state="$HOME/.local/share/unkernel-dev"
prefix="$state/$language/$version"
mkdir -p "$project" "$prefix/bin" "$prefix/roots"
cd "$project"
exec 9>"$state/setup.lock"
flock 9

if [[ $language == python ]]; then
    uv python install "$version"
    if [[ ! -x "$prefix/venv/bin/python" ]]; then
        uv venv --managed-python --python "$version" "$prefix/venv"
    fi
    if [[ ! -e pyproject.toml ]]; then
        uv init --bare --no-workspace --no-pin-python --python '>=3.11' --name sandbox .
    fi
    if [[ -e .venv && ! -L .venv ]]; then
        echo "An existing .venv directory belongs to this project. Move it before changing Python versions." >&2
        exit 1
    fi
    ln -sfnT "$prefix/venv" .venv
    uv python pin "$version"
    ln -sfnT "$prefix/venv/bin" "$prefix/python-bin"
    bin="$prefix/python-bin"
    install="$prefix/venv"
elif (( $# == 0 )) && [[ $language != gleam && $language != clojure && $language != elixir ]]; then
    tool=$language
    command_name=$language
    if [[ $language == ruby ]]; then export MISE_RUBY_COMPILE=false; fi
    if [[ $language == otp ]]; then
        tool=erlang
        command_name=erl
        # Hex publishes ARM64 builds for Ubuntu 24.04 that also run on Debian 13.
        export MISE_ERLANG_PRECOMPILED_OS=ubuntu-24.04 MISE_ERLANG_COMPILE=false
    fi
    spec="$tool@$version"
    # An earlier release registered the Nix toolchain at this same mise version.
    previous=$(mise where "$spec" 2>/dev/null || true)
    if [[ -L $previous && $previous -ef $prefix && ! -e /etc/NIXOS ]]; then unlink "$previous"; fi
    if [[ $language == php && ! ( -e /etc/NIXOS && -x $previous/bin/php ) ]]; then
        url="https://try-images.tsiry-sandratraina.com/runtimes/php/$checksum/php-$version.tar.gz"
        spec="http:php[url=$url,checksum=sha256:$checksum,bin_path=bin]@$version"
    fi
    mise use --pin "$spec"
    executable=$(mise which --tool "$spec" "$command_name")
    # Include companion commands shipped by the release, such as npm and npx.
    bin=$(dirname "$executable")
    if [[ $language == php && -x /usr/bin/apt-get ]] && ! "$executable" -r 'exit(extension_loaded("sodium") ? 0 : 1);' >/dev/null 2>&1; then
        echo "Installing shared libraries for PHP $version"
        sudo apt-get -o Acquire::Retries=2 -o Acquire::Languages=none update --error-on=any
        sudo apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends \
            libargon2-1 libcurl4t64 libonig5 libreadline8t64 libsodium23 libsqlite3-0 libssl3t64 libxml2 zlib1g
        "$executable" -r 'exit(extension_loaded("sodium") ? 0 : 1);'
    fi
elif [[ $language == elixir || $language == clojure ]]; then
    # Older workspaces contain toolchains linked by an earlier provisioner.
    previous=$(mise where "$language@$version" 2>/dev/null || true)
    if [[ -L $previous && $previous -ef $prefix ]]; then unlink "$previous"; fi
    if command -v apt-get >/dev/null; then
        if [[ $language == elixir ]]; then
            deps=(erlang-base erlang-dev erlang-parsetools erlang-tools erlang-ssl erlang-inets erlang-public-key)
        else
            deps=(default-jdk-headless)
        fi
        if ! dpkg-query -W -f='${db:Status-Status}\n' "${deps[@]}" 2>/dev/null | grep -cx installed | grep -qx "${#deps[@]}"; then
            sudo apt-get -o Acquire::Retries=2 -o Acquire::Languages=none update --error-on=any
            sudo apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends "${deps[@]}"
        fi
    elif [[ -d $prefix/bin ]]; then
        export PATH="$prefix/bin:$PATH"
    fi
    spec="$language@$version"
    if [[ $language == elixir ]]; then
        otp=$(erl -noshell -eval 'io:format("~s", [erlang:system_info(otp_release)]), halt().')
        spec="$spec-otp-$otp"
    fi
    mise use --pin "$spec"
    commands=("$language" clj)
    if [[ $language == elixir ]]; then commands=(elixir mix iex elixirc); fi
    for cmd in "${commands[@]}"; do
        program=$(mise which --tool "$spec" "$cmd")
        ln -sfnT "$program" "$prefix/bin/$cmd"
    done
    bin="$prefix/bin"
elif [[ $language == gleam ]]; then
    # Retire only older links created by this script. Keep the original
    # toolchain and its Erlang binaries for projects already using them.
    previous=$(mise where "gleam@$version" 2>/dev/null || true)
    if [[ -L $previous && $previous -ef $prefix ]]; then
        unlink "$previous"
    fi
    mise use --pin "gleam@$version"
    gleam=$(mise which --tool "gleam@$version" gleam)
    ln -sfnT "$gleam" "$prefix/bin/gleam"
    bin="$prefix/bin"
    # Gleam's default target runs on Erlang. Debian supplies the BEAM runtime.
    if ! command -v erl >/dev/null && command -v apt-get >/dev/null; then
        sudo apt-get -o Acquire::Retries=2 -o Acquire::Languages=none update --error-on=any
        sudo apt-get -o DPkg::Lock::Timeout=120 install -y --no-install-recommends erlang-base erlang-dev erlang-parsetools erlang-tools
    elif [[ -d $state/gleam/1.19.2/roots/1/bin ]]; then
        # Existing NixOS workspaces already have this BEAM runtime.
        for command in erl erlc escript; do
            ln -sfnT "$state/gleam/1.19.2/roots/1/bin/$command" "$bin/$command"
        done
    fi
else
    export PATH=/run/current-system/sw/bin:$PATH
    export NIX_SSL_CERT_FILE=/etc/ssl/certs/ca-bundle.crt
    # BusyBox starts nix-daemon independently of the login shell. An early
    # local-store connection would try to open its root-owned database.
    export NIX_REMOTE=daemon
    for ((attempt=0; attempt<90; attempt++)); do
        [[ -S /nix/var/nix/daemon-socket/socket ]] && break
        sleep 1
    done
    index=0
    for package in "$@"; do
        root="$prefix/roots/$index"
        if [[ ! -d "$root" ]]; then
            nix-store --realise "$package" --add-root "$root"
        fi
        for tool in "$package"/bin/*; do
            [[ -x $tool && ! -d $tool ]] || continue
            link="$prefix/bin/${tool##*/}"
            [[ -e $link ]] || ln -s "$tool" "$link"
        done
        ((index+=1))
    done
    bin="$prefix/bin"
    install=$prefix
fi

# Register the already installed toolchain with mise without rebuilding it.
if [[ -n ${install:-} ]]; then
    tool=$language
    if ! mise where "$tool@$version" >/dev/null 2>&1; then
        mise link "$tool@$version" "$install"
    fi
    mise use --pin "$tool@$version"
fi

# Keep PATH stable across switches. New commands see the selected version
# immediately, while processes already running keep their original binary.
ln -sfnT "$bin" "$state/next-bin"
mv -Tf "$state/next-bin" "$state/bin"
# shellcheck disable=SC2016 # The login shell expands HOME and PATH.
hook='export PATH="$HOME/.local/share/unkernel-dev/bin:$PATH"'
login="$HOME/.profile"
for file in "$HOME/.bash_profile" "$HOME/.bash_login"; do
    if [[ -f $file ]]; then login=$file; break; fi
done
for file in "$login" "$HOME/.bashrc"; do
    if ! grep -Fqx "$hook" "$file" 2>/dev/null; then printf '\n%s\n' "$hook" >>"$file"; fi
done
echo "$language $version is ready in $project"
