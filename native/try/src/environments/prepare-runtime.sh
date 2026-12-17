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
if [[ $language == clojure || $language == elixir || $language == gleam ]]; then
    companion=$1
    shift
    prefix="$prefix/$companion"
fi
mkdir -p "$project" "$prefix/bin" "$prefix/roots"
cd "$project"
exec 9>"$state/setup.lock"
flock 9
if [[ $language == otp || $language == elixir || $language == gleam ]]; then
    # Hex publishes ARM64 builds for Ubuntu 24.04 that also run on Debian 13.
    export MISE_ERLANG_PRECOMPILED_OS=ubuntu-24.04 MISE_ERLANG_COMPILE=false
fi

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
elif (( $# == 0 )) && [[ -z ${companion:-} ]]; then
    tool=$language
    command_name=$language
    if [[ $language == ruby ]]; then export MISE_RUBY_COMPILE=false; fi
    if [[ $language == otp ]]; then
        tool=erlang
        command_name=erl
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
elif [[ -n ${companion:-} ]]; then
    spec="$language@$version"
    previous=$(mise where "$spec" 2>/dev/null || true)
    if [[ -L $previous && $previous -ef $state/$language/$version ]]; then unlink "$previous"; fi
    case "$language" in
        clojure) dependency="java@$companion"; commands=(clojure clj) ;;
        elixir) dependency="erlang@$companion"; spec="$spec-otp-${companion%%.*}"; commands=(elixir elixirc iex mix) ;;
        gleam) dependency="erlang@$companion"; commands=(gleam) ;;
    esac
    mise use --pin "$dependency" "$spec"
    dependency_bin=$(mise where "$dependency")/bin
    if [[ $language == clojure ]]; then ln -sfnT "${dependency_bin%/bin}" "$prefix/bin/java-home"; fi
    for program in "$dependency_bin"/*; do
        ln -sfnT "$program" "$prefix/bin/${program##*/}"
    done
    for cmd in "${commands[@]}"; do
        program=$(mise which --tool "$spec" "$cmd")
        ln -sfnT "$program" "$prefix/bin/$cmd"
    done
    if [[ $language == gleam ]]; then
        # BEAM files built on a newer OTP can fail to load on an older one.
        # Share downloaded packages, but keep each compiler pair's output separate.
        for mode in dev prod lsp; do
            directory="$project/build/$mode"
            target="$directory/.erlang-$version-$companion"
            mkdir -p "$target"
            output="$directory/erlang"
            if [[ ! -L $output && -e $output ]]; then
                # Preserve the pre-existing output from an older workspace.
                backup=$(mktemp -d "$directory/.previous-erlang.XXXXXX")
                mv -T "$output" "$backup/erlang"
            elif [[ -L $output && $(readlink "$output") != .erlang-* ]]; then
                continue # Respect a project-owned output symlink.
            fi
            ln -sfnT "${target##*/}" "$output"
        done
    fi
    bin="$prefix/bin"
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
    if [[ $language == clojure ]]; then
        # shellcheck disable=SC2016
        java_hook='export JAVA_HOME="$HOME/.local/share/unkernel-dev/bin/java-home"'
        if ! grep -Fqx "$java_hook" "$file" 2>/dev/null; then printf '\n%s\n' "$java_hook" >>"$file"; fi
    fi
    if ! grep -Fqx "$hook" "$file" 2>/dev/null; then printf '\n%s\n' "$hook" >>"$file"; fi
done
echo "$language $version is ready in $project"
