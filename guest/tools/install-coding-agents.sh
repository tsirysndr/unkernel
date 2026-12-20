#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
# Stage Linux release binaries without running target executables.
set -euo pipefail
. "$(dirname "$0")/../../kernel/tools/env.sh"

dest=${1:?image root required}
arch=${2:?guest architecture required}
platform=${3:?expected glibc, musl or nixos}
cache=${4:-"$vendor/downloads/coding-agents"}
grok_version=2.0.21
cursor_version=2026.12.15-99da7c2
amp_version=0.0.1796961643-g2f103c
agy_release=1.5.28-5974023193100288
opencode_version=2.5.1
codex_version=0.174.0
claude_version=2.1.332
devin_version=3000.17.16
pi_version=1.9.1
node_version=24.23.0
glibc_version=2.41-12+deb13u5
libgcc_version=14.2.0-19

case "$arch" in
    aarch64)
        grok_sum=8f2f086ffa707f7780f8633f0ef25257d963e41f353a768a0f079709180dc825
        cursor_sum=9a0046ecf1269b3f58e2254ac2329f2694e40c6ecc1829434597f0bf8bf37c3c
        glow_arch=arm64
        glow_sum=909b02376eafd60480e19b2549aded0ee7e5533c438aa0bdabafcb144bc16991
        leaf_sum=f07a87be4c6ccbabd2864bc61c1d72aa249d832cf1b2a01bed980529b19ef125
        upstream=arm64
        agy_arch=arm
        opencode_arch=arm64
        deb_arch=arm64
        loader=ld-linux-aarch64.so.1
        amp_sum=65a9b68d32915217552db95baf4154ea7c140dbb28ae1f0bc04de611320afbed
        agy_sum=c2a9aafa35914b4c17409b7719b4112d8d37c0c9eef1d62fea7d1679b2a0b086
        opencode_sum=c9d41425539eb25d55270ef97ab8ea24275f533d34d2eb08ce7101fb41207b14
        opencode_musl_sum=9e2e606b4a78e98643cc51b160b5d7e78ca656275e8e067b7a37597bd6c8831c
        codex_sum=0e9d1672dababe7ff0acdb78126d44faefaba7481805e7f1adad6f96e371275f
        claude_sum=b76015ad1663566187a721e5641f6190722c0d2f95bfc35ff42ef4781fae0fa3
        claude_musl_sum=03aecafd85b1f8668bb50bbb18ca5745e68b83c7ba38064dd2acce5d6e0afa5f
        devin_sum=1e79ca5f3ecb7d122c701d26d5dfd61fa43d1d5e831e83c6726c5e2a0f997cde
        node_sum=2887a787e600588c0bac69748f8544b5627aff1e6957634225e6f59940297d7b
        node_musl_sum=6baa6960de9189c37938a220e9c05cb6c712797b2b263e08dae760ed35d3939d
        libstdc_sum=6669b0c52a2e7c6af9adfdabce3ff6e286065cdfbc7b85280862b5f799daebee
        glibc_sum=0966fc3da1a26cc57647c68b5736f791b6e7eb498173a7993f63b6c89b4ed4f5
        libgcc_sum=1108bc87879833d6d9a145f22a4a15cddb34e065b4b5f4b97bee586adbac2851
        gcc_base_sum=34ee90679b018c0e64234747a4c4c0ae6b7f63541115037465a8627c2dfbc594 ;;
    x86_64)
        grok_sum=c2e1e0e9b2fdc73e22ca750b739661e937f235ae5813dd2c4549c350f55bc08a
        cursor_sum=af67770ce88e20bd9271acf9f72f2b734aa8a1b4d2d3b557691358ced1c46343
        glow_arch=x86_64
        glow_sum=cd7d25a9dda31e658b543b22628838f84fb4752d531ddbef882c3ef8133096d7
        leaf_sum=4037cbe69a24820921ad56f2c43595c52563ec57ffce80e9b9cf53d2e2c40cf7
        upstream=x64
        agy_arch=x64
        opencode_arch=x64-baseline
        deb_arch=amd64
        loader=ld-linux-x86-64.so.2
        amp_sum=6632992ca8dbb22a445db0d7b8f75ca2405fb3ca6f17b859be747e387b19f53b
        agy_sum=ed4c848e4685f012b337763402243a5532cb8a87d57cbc9cd1e5eaed2077fc76
        opencode_sum=a8899a01c7a10c1d57d03796091e43d1d72d748b6b817c9b4806e83378e0ab53
        opencode_musl_sum=0b352521f61dd7bd20f6fa1c074c242c05f599e851c1b59728e984e90cb3afeb
        codex_sum=f724403204e9c42ce4d4f7d4a3de15b1d7aadb267cd0dd86e1f8d6e6da54aca1
        claude_sum=e9f53728e093fb9bea7e9c75094b6cfd7e6a82ee3791efbbf22238d6695f6220
        claude_musl_sum=d8af975627cf41dea803f68aa04890949cb622d197a5306566489f72ee757553
        devin_sum=5cba0c2d804949ef864fc6933efd61fddfd0b413fbc4d66e8c9a966895f6b9f1
        node_sum=2fc22187ff0f84142061112bb34fa8e1f5161172f0735b8aa98ba45917fa2369
        node_musl_sum=8bec239bb1d4f6eb4fce80a4d36d73aa639e5ef4a30e9c4bd10e4a041468f2b3
        libstdc_sum=ab1fa05837aa7a92aae748fd07a18a35f7d18bb4a71c4724fe2bbf0e32089de0
        glibc_sum=b59b0625cd1a791375d40dab23a4d5d3d0641e3d0a773501becdc3725b7f99cf
        libgcc_sum=3c71917b490d1a17aed43196a2787a256ecf060526cdb20216a74bedc061b150
        gcc_base_sum=5b6825de4263824b78c4c51f6476414f3b4e89c2ab63e81dc8b9b5501e867cf6 ;;
    *) echo "unsupported coding agent architecture: $arch" >&2; exit 2 ;;
esac
case "$platform" in
    glibc|nixos) suffix= ;;
    musl) suffix=-musl; opencode_sum=$opencode_musl_sum; claude_sum=$claude_musl_sum ;;
    *) echo "unsupported coding agent platform: $platform" >&2; exit 2 ;;
esac

bin=$dest/usr/local/bin
private=/usr/local/libexec/unkernel-coding-agents
mkdir -p "$bin" "$cache"
cache=$(cd "$cache" && pwd)
temp=$(mktemp -d "$cache/.install.XXXXXXXX")
trap 'rm -rf "$temp"' EXIT

# Parallel distro builds can share completed downloads.
get() {
    archive=$cache/$1
    if [[ -f $archive && $(sha256_of "$archive") == "$3" ]]; then
        return
    fi
    fetch_verified "$2" "$temp/download" "$3"
    mv -f "$temp/download" "$archive"
}

if [[ $platform != glibc ]]; then
    deb=libc6_${glibc_version}_$deb_arch.deb
    get "$deb" "https://deb.debian.org/debian/pool/main/g/glibc/$deb" "$glibc_sum"
    mkdir -p "$temp/libc" "$dest$private/lib" "$dest/usr/local/share/doc/unkernel-coding-agents"
    # These are the only glibc files needed by the wrapped CLIs.
    lib=./usr/lib/$arch-linux-gnu
    ar p "$archive" data.tar.xz | tar -xJf - -C "$temp/libc" \
        "$lib/$loader" "$lib/libc.so.6" "$lib/libpthread.so.0" "$lib/libdl.so.2" "$lib/libm.so.6" "$lib/librt.so.1" "$lib/libutil.so.1" \
        ./usr/share/doc/libc6/copyright
    cp "$temp/libc/$lib/"* "$dest$private/lib/"
    ln -sfn libc.so.6 "$dest$private/lib/libc.so"
    install -m 644 "$temp/libc/usr/share/doc/libc6/copyright" \
        "$dest/usr/local/share/doc/unkernel-coding-agents/glibc-copyright"

    # Amp loads this at runtime. Use the glibc build even in musl guests.
    deb=libgcc-s1_${libgcc_version}_$deb_arch.deb
    get "$deb" "https://deb.debian.org/debian/pool/main/g/gcc-14/$deb" "$libgcc_sum"
    ar p "$archive" data.tar.xz | tar -xJf - -C "$temp/libc" "$lib/libgcc_s.so.1"
    install -m 644 "$temp/libc/$lib/libgcc_s.so.1" "$dest$private/lib/"
    deb=gcc-14-base_${libgcc_version}_$deb_arch.deb
    get "$deb" "https://deb.debian.org/debian/pool/main/g/gcc-14/$deb" "$gcc_base_sum"
    ar p "$archive" data.tar.xz | tar -xJOf - ./usr/share/doc/gcc-14-base/copyright \
        >"$dest/usr/local/share/doc/unkernel-coding-agents/libgcc-copyright"
    deb=libstdc++6_${libgcc_version}_$deb_arch.deb
    get "$deb" "https://deb.debian.org/debian/pool/main/g/gcc-14/$deb" "$libstdc_sum"
    ar p "$archive" data.tar.xz | tar -xJOf - "./usr/lib/$arch-linux-gnu/libstdc++.so.6.0.33" \
        > "$dest$private/lib/libstdc++.so.6"
fi


put() {
    local cmd=$1
    test -s "$temp/tool"
    if [[ $platform == nixos && ( $cmd == opencode || $cmd == claude ) ]] ||
       [[ $platform != glibc && ( $cmd == amp || $cmd == leaf ) ]]; then
        install -m 755 "$temp/tool" "$dest$private/$cmd"
        cat >"$temp/wrapper" <<SH
#!/bin/sh
exec $private/lib/$loader --argv0 "\$0" --library-path $private/lib $private/$cmd "\$@"
SH
        install -m 755 "$temp/wrapper" "$bin/$cmd"
    else
        install -m 755 "$temp/tool" "$bin/$cmd"
    fi
    rm "$temp/tool"
}

glow=glow_3.1.0_Linux_$glow_arch
get "$glow.tar.gz" "https://github.com/charmbracelet/glow/releases/download/v3.1.0/$glow.tar.gz" "$glow_sum"
tar -xzOf "$archive" "$glow/glow" >"$temp/tool"
put glow
mkdir -p "$dest/usr/local/share/doc/glow"
tar -xzOf "$archive" "$glow/LICENSE" >"$dest/usr/local/share/doc/glow/LICENSE"
get "leaf-1.29.3-linux-$glow_arch" "https://github.com/RivoLink/leaf/releases/download/1.29.3/leaf-linux-$glow_arch" "$leaf_sum"
cp "$archive" "$temp/tool"
put leaf
get leaf-1.29.3.LICENSE https://raw.githubusercontent.com/RivoLink/leaf/1.29.3/LICENSE \
    98c9cd0ac4bcc0b30d8cbb7c09a311196dea27b158c65d6caadfb073c090af71
mkdir -p "$dest/usr/local/share/doc/leaf"
install -m 644 "$archive" "$dest/usr/local/share/doc/leaf/LICENSE"

# Stage the unified Grok Build executable directly so image builds never
# execute target code or initialize an account in the builder's home.
asset=agent-host-$grok_version-linux-$arch
get "grok-$grok_version-$arch" "https://storage.googleapis.com/grok-build-public-artifacts/cli/unified/$asset" "$grok_sum"
install -m 755 "$archive" "$bin/grok"

# Keep Cursor's own launcher, native modules and worker together. It discovers
# its resources relative to the resolved launcher path.
get "cursor-$cursor_version-linux-$upstream.tar.gz" \
    "https://downloads.cursor.com/lab/$cursor_version/linux/$upstream/agent-cli-package.tar.gz" "$cursor_sum"
cursor_root=$private/cursor-$cursor_version
mkdir -p "$dest$cursor_root"
tar -xzf "$archive" --strip-components=1 -C "$dest$cursor_root"
if [[ $platform != glibc ]]; then
    # Use the guest's private glibc for the dynamic executables. Leave
    # bundled single-executable Node payloads byte-for-byte intact.
    # Let Cursor detect the libc loaded by Node instead of probing the host ldd.
    sed 's|"/usr/bin/ldd"|"/usr/local/libexec/unkernel-coding-agents/lib/ldd"|g' "$dest$cursor_root/index.js" >"$temp/cursor-index.js"
    cat "$temp/cursor-index.js" >"$dest$cursor_root/index.js"
    executables=(node cursor-agent-sea cursor-agent-worker-sea)
    if [[ $arch == aarch64 ]]; then executables+=(cursorsandbox); fi
    for name in "${executables[@]}"; do
        mv -f "$dest$cursor_root/$name" "$dest$cursor_root/$name.bin"
        cat >"$dest$cursor_root/$name" <<SH
#!/bin/sh
exec $private/lib/$loader --argv0 "\$0" --library-path $private/lib $cursor_root/$name.bin "\$@"
SH
        chmod 755 "$dest$cursor_root/$name"
    done
fi
# The VM root filesystem can hide absolute host-backed symlinks from a guest.
rm -f "$bin/cursor-agent"
cat >"$bin/cursor-agent" <<SH
#!/bin/sh
exec "$cursor_root/cursor-agent" "\$@"
SH
chmod 755 "$bin/cursor-agent"
ln -sfn cursor-agent "$bin/agent"
COPILOT_NODE="$cursor_root/node" "$(dirname "$0")/install-copilot.sh" "$dest" "$arch" "$platform" "$cache"
"$(dirname "$0")/install-stencil.sh" "$dest" "$arch" "$platform" "$cache"

asset=amp-linux-$upstream.gz
get "amp-$amp_version-$upstream.gz" "https://static.ampcode.com/cli/$amp_version/$asset" "$amp_sum"
gzip -dc "$archive" >"$temp/tool"
put amp

asset=cli_linux_${upstream}_musl.tar.gz
get "agy-$agy_release-$upstream-musl.tar.gz" \
    "https://storage.googleapis.com/antigravity-public/antigravity-cli/$agy_release/linux-$agy_arch-musl/$asset" "$agy_sum"
tar -xzOf "$archive" antigravity >"$temp/tool"
put agy

pkg=cli-linux-$opencode_arch$suffix
asset=$pkg-$opencode_version.tgz
get "$asset" "https://registry.npmjs.org/@opencode/$pkg/-/$asset" "$opencode_sum"
tar -xzOf "$archive" package/bin/opencode >"$temp/tool"
put opencode

codex_target=codex-$arch-unknown-linux-musl
asset=$codex_target.tar.gz
get "$codex_target-$codex_version.tar.gz" \
    "https://github.com/openai/codex/releases/download/rust-v$codex_version/$asset" "$codex_sum"
tar -xzOf "$archive" "$codex_target" >"$temp/tool"
put codex

get "claude-$claude_version-$upstream$suffix.zst" \
    "https://downloads.claude.ai/claude-code-releases/$claude_version/linux-$upstream$suffix/claude.zst" "$claude_sum"
zstd -dcq "$archive" >"$temp/tool"
put claude

asset=devin-$devin_version-$arch-unknown-linux.tar.gz
get "$asset" "https://static.devin.ai/cli/$devin_version/$asset" "$devin_sum"
# Keep the upstream layout so the static executable can find its helper and docs.
mkdir -p "$temp/devin" "$dest/usr/local/libexec" "$dest/usr/local/share/devin"
tar -xzf "$archive" -C "$temp/devin" bin/devin libexec/devin-telemetry share/devin/
install -m 755 "$temp/devin/bin/devin" "$bin/devin"
install -m 755 "$temp/devin/libexec/devin-telemetry" "$dest/usr/local/libexec/devin-telemetry"
cp -R "$temp/devin/share/devin/." "$dest/usr/local/share/devin/"

# Use the same package and locked dependencies as the Pi installer. Keep its
# Node runtime private so distro packages and other guests can choose their own.
node_origin=https://nodejs.org/dist
if [[ $platform == musl ]]; then
    node_origin=https://unofficial-builds.nodejs.org/download/release
    node_sum=$node_musl_sum
fi
node_release=node-v$node_version-linux-$upstream$suffix
asset=$node_release.tar.xz
get "$asset" "$node_origin/v$node_version/$asset" "$node_sum"
pi_root=$private/pi
pi_stage=$temp/pi
mkdir -p "$pi_stage"
tar -xJf "$archive" -C "$pi_stage" --strip-components=1 \
    "$node_release/bin/node" "$node_release/lib/node_modules/npm" "$node_release/LICENSE"
ln -s ../lib/node_modules/npm/bin/npm-cli.js "$pi_stage/bin/npm"
ln -s ../lib/node_modules/npm/bin/npx-cli.js "$pi_stage/bin/npx"

pi_origin=https://pi.dev/api/installer/releases/$pi_version
get "pi-$pi_version-package.json" "$pi_origin/package.json" \
    addb6e39eb3b0abd9097dbff178fe59a3391506f1d43e99acb0943f872419c56
cp "$archive" "$pi_stage/package.json"
get "pi-$pi_version-package-lock.json" "$pi_origin/package-lock.json" \
    0313595e5e2c9fb490f1b2aeb2612e33c46070d2e83f9cec95d74428f397ded8
cp "$archive" "$pi_stage/package-lock.json"

# The host Node handles cross-builds. Native builders without a system Node
# can use the runtime they just unpacked.
build_node=$(command -v node || printf '%s\n' "$pi_stage/bin/node")
(
    cd "$pi_stage"
    "$build_node" lib/node_modules/npm/bin/npm-cli.js ci \
        --cache "$cache/pi-npm" --omit=dev --include=optional --ignore-scripts \
        --min-release-age=0 --no-audit --no-fund
)

if [[ $platform == nixos ]]; then
    # Patch the search path first. Changing both fields in one invocation
    # breaks the ARM64 release ELF with the builder's patchelf.
    "${PATCHELF:-patchelf}" --set-rpath "$private/lib" "$pi_stage/bin/node"
    "${PATCHELF:-patchelf}" --set-interpreter "$private/lib/$loader" "$pi_stage/bin/node"
fi

test -f "$pi_stage/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js"
# A Debian-derived profile can already carry Pi from its base image.
mkdir -p "$dest$private"
rm -rf "$dest$pi_root"
mv "$pi_stage" "$dest$pi_root"
cat >"$temp/wrapper" <<SH
#!/bin/sh
export PATH="$pi_root/bin:\$PATH"
exec "$pi_root/bin/node" "$pi_root/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js" "\$@"
SH
install -m 755 "$temp/wrapper" "$bin/pi"
