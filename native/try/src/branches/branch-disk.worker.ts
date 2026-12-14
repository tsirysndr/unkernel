// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { dataDiskInfo, openDataDisk } from "../../../../js/web/disk.ts";
import { OpfsDisk } from "../../../../js/core/opfs-disk.ts";

self.onmessage = async ({ data: { name, disk, opfs } }) => {
    try {
        const backend = opfs ? "opfs" : "idb";
        if ((await dataDiskInfo({ name, backend })).complete) throw new Error("Branch destination already has a disk");
        const copy = await openDataDisk({ name, backend, template: new Uint8Array(await disk.arrayBuffer()) });
        let state;
        try {
            if (!copy.seeded || !copy.persistent) throw new Error("Branch disk was not initialized");
            state = copy.snapshotState();
        } finally {
            if (copy instanceof OpfsDisk) copy.close();
            else await copy.store?.close?.();
        }
        self.postMessage({ state });
    } catch (error) {
        self.postMessage({ error: String(error) });
    }
};
