// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { DATA_DISK_VERSION } from "../../../../js/web/disk.ts";
import { removeOpfsDisk } from "../../../../js/web/opfs.ts";
import { type BranchNode, deletedBranch, markDeletion } from "./branch-history.ts";
import { dataDiskNameFor } from "../gateway/session.ts";
import { LINK_RE } from "../gateway/registration.ts";

import { removeSnapshot, slotKey } from "./local-snapshot.ts";

function removeDatabase(name: string) {
    return new Promise<void>((resolve, reject) => {
        const req = indexedDB.deleteDatabase(name);
        const timeout = setTimeout(
            () => reject(new Error("Close other tabs using this branch, then retry deletion.")),
            10000,
        );
        req.onsuccess = () => {
            clearTimeout(timeout);
            resolve();
        };
        req.onerror = () => {
            clearTimeout(timeout);
            reject(req.error);
        };
    });
}

export async function deleteBranch(node: BranchNode, released = false) {
    const link = node.link;
    if (!link || !LINK_RE.test(link)) throw new Error("Branch restore link unavailable");
    markDeletion(node, "pending");
    if (new URLSearchParams(location.search).get("id") === link && !released) {
        location.reload();
        return;
    }
    await navigator.locks.request("kw.try.delete." + link, async () => {
        if (deletedBranch(link)?.deletion === "done") return;
        const name = dataDiskNameFor(link);
        const distro = new URLSearchParams(node.search).get("distro");
        for (const suffix of ["", "-a", "-b"]) await removeSandboxDisk(name + suffix, distro);
        await removeSnapshot(link);
        localStorage.removeItem(slotKey(link));
        markDeletion(node, "done");
    });
}

export async function removeSandboxDisk(name: string, distro: string | null) {
    if (distro && ["freebsd", "netbsd", "openbsd"].includes(distro)) {
        await removeDatabase("kwdisk:" + name + "-" + distro);
    } else {
        const disk = name + "-" + DATA_DISK_VERSION;
        if (typeof navigator.storage?.getDirectory === "function") {
            for (let attempt = 0; ; attempt++) {
                try {
                    await removeOpfsDisk(disk);
                    break;
                } catch (error) {
                    if (attempt >= 20 || !(error instanceof Error && error.name === "DiskInUseError")) throw error;
                    await new Promise((resolve) => setTimeout(resolve, 200));
                }
            }
        }
        await removeDatabase("kwdisk:" + disk);
    }
}
