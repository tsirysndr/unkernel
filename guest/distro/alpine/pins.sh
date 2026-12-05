# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Pooya Parsa <pooya@pi0.io>
# Pinned inputs of the Alpine image (build.sh), sourced: the aarch64
# minirootfs, and the packages the build adds (ALPINE_APKS: "FILE SHA256"
# per line, from main of the same release: doas and its sudo shim, plus
# bash and its runtime dependencies for neofetch). ALPINE_TARBALL=file overrides the download.
ALPINE_VERSION=3.24.4
ALPINE_TARBALL_NAME="alpine-minirootfs-$ALPINE_VERSION-aarch64.tar.gz"
ALPINE_URL="https://dl-cdn.alpinelinux.org/alpine/v${ALPINE_VERSION%.*}/releases/aarch64/$ALPINE_TARBALL_NAME"
ALPINE_SHA256=4b14c18f7e90a063b61462ea1462a5732c154bf6adad594974fe6487cd98a8de
ALPINE_APKS_URL="https://dl-cdn.alpinelinux.org/alpine/v${ALPINE_VERSION%.*}/main/aarch64"
ALPINE_APKS="
doas-6.8.2-r8.apk 7d35ce1a0a76de43f7621e2099e45bfd83e6d8cf667db657633ab1f374d05f72
doas-sudo-shim-0.2.0-r0.apk 731e5a2b9e564c66c10fa98f5db2dc8f8c55ae31017ec5068744d31116691822
bash-5.3.9-r1.apk 95f4f976bdf2f4ca18ff41c32916eb6d7b12a0dae12504d55d04427460d6542f
libncursesw-6.6_p20260516-r0.apk 51a7aa4b3ec40b144d0801c0544e0a9f62e2a41d04b6067bb5e95786040741c6
ncurses-terminfo-base-6.6_p20260516-r0.apk e0c546b9461bdce206a90bc720cb69aa4628b5a5b8d908c3e5084e00f28f6a9d
libgcc-15.2.0-r5.apk 369aaa6e9d099a737bad6dd3e6c2fe7bb1547ca26d22b94ee0411228f709b403
libstdc++-15.2.0-r5.apk 2302e766d4e4926038ec166ecb85837ee884576115236ddb565e3a5fca4a11d7
readline-8.3.3-r1.apk 9f0ae0923c02b0d6aba62e9173542b65396ba3f0efefcbf087ea32f1120e7b34
"
