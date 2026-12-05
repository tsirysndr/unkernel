// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
// Configure the packages with Debian's dpkg in an in-memory arm64 chroot.
import {readFileSync, writeFileSync} from "node:fs";
import {bundledBoot, createKernel} from "../../../js/node.ts";
const [kernel, input, output] = process.argv.slice(2);
const module = await WebAssembly.compile(readFileSync(kernel));
const vm = await createKernel({
    kernel: module, memoryMiB: 1536, cmdline: bundledBoot(module).cmdline + " kw.root=base",
    disks: [{kind: "file", path: input, readOnly: true}],
});
try {
    const install = await vm.exec("sh", ["-ec", `
        mkdir /tmp/stage /tmp/root
        cd /tmp/stage
        tar xf /dev/wda --exclude=./console
        cd /tmp/root
        tar xzf /tmp/stage/rootfs.tar.gz
        rm /tmp/stage/rootfs.tar.gz
        tar xf /dev/wda --strip-components=2 --no-same-owner ./console
        mount --bind /tmp/stage mnt
        mount --bind /dev dev
        mount -t proc proc proc
        chroot . /bin/sh -ec 'export PATH=/usr/sbin:/usr/bin:/sbin:/bin DEBIAN_FRONTEND=noninteractive; dpkg -i /mnt/*.deb; dpkg --audit; dpkg-query -W bash sudo iputils-ping'
        mv mnt/btop-arm64 usr/bin/btop
        umount proc dev mnt
        rm -rf /tmp/stage
        tar czf /tmp/configured.tar.gz .
    `], {user:"root", timeout:240000});
    if (install.exitCode !== 0) throw new Error(install.stdout + install.stderr);
    const result = await vm.exec("cat", ["/tmp/configured.tar.gz"], {user:"root", encoding:"buffer", maxBuffer:256 << 20, timeout:120000});
    if (result.exitCode !== 0) throw new Error("cannot read installed rootfs");
    writeFileSync(output, result.stdout);
} finally {
    vm.stop({reason:"Debian package install finished"});
}
