// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { CowDisk, HttpBase, paddedDiskBase } from "../../../../js/core/block.ts";
import { createKernelOn } from "../../../../js/core/create-kernel.ts";
import { KernelInstance, type KernelHandle } from "../../../../js/core/instance.ts";
import { WorkerKernel } from "../../../../js/core/worker-host.ts";
import { decodeKwsparse } from "../../../../js/core/kwsparse.ts";
import { IdbStore } from "../../../../js/web/disk.ts";
import { browserDiskFetch } from "../../../../js/web/range-cache.ts";
import { webPlatform } from "../../../../js/web/platform.ts";
import { runBsdMaintenance } from "./bsdHerdr.ts";

type System = "freebsd" | "netbsd" | "openbsd";

function resizeScript(system: System, sectors: number) {
    const dev = {freebsd: "/dev/kwblk1", netbsd: "/dev/ld1a", openbsd: "/dev/rkwd1a"}[system];
    // The immutable Try images have a single root filesystem starting at sector zero.
    const label = system === "openbsd" ? `disklabel kwd1 > /tmp/label
awk -v sectors=${sectors} '
/^boundend:/ || /^total sectors:/ {$NF=sectors}
/^[[:space:]]*[ac]:/ {if ($3 != 0) exit 1; $2=sectors}
/^[[:space:]]*[bd-p]:/ {exit 1}
{print}' /tmp/label > /tmp/newlabel
disklabel -R kwd1 /tmp/newlabel` : "";
    const grow = system === "netbsd" ? "resize_ffs" : "growfs";
    return `set -eu
PATH=/sbin:/usr/sbin:/bin:/usr/bin
${label}
${system === "netbsd" ? "mount -u -w /\nrm -f /dev/rld1a\nln /dev/ld1a /dev/rld1a\nmount /dev/ld1a /mnt\numount -R /mnt\nfsck_ffs -F -n" : "fsck_ffs -p"} ${dev}
${grow} -y -s ${sectors} ${dev}
${system === "openbsd" ? "fsck_ffs -p " + dev : ""}
mount -r ${dev.replace("/dev/r", "/dev/")} /mnt
df -k /mnt | awk 'NR==2 && $2 > ${Math.floor(sectors * 0.4)} {ok=1} END {exit !ok}'
umount ${system === "netbsd" ? "-R " : ""}/mnt
sync`;
}

async function netbsdMaintenance(vm: KernelHandle, script: string, signal: AbortSignal) {
    const reader = vm.output.getReader();
    const abort = () => { void reader.cancel(); };
    signal.addEventListener("abort", abort, {once: true});
    const decoder = new TextDecoder();
    let output = "";
    let entered = false, sent = false;
    try {
        for (;;) {
            signal.throwIfAborted();
            const {value, done} = await reader.read();
            if (done) throw Error("NetBSD maintenance console closed: " + output.slice(-400));
            output = (output + decoder.decode(value, {stream: true})).slice(-4096);
            if (!entered && /pathname of shell|RETURN for .*sh/i.test(output)) {
                vm.write("\r");
                entered = true;
                output = "";
            } else if (!sent && /#\s*$/.test(output)) {
                const quoted = script.replaceAll("'", "'\\''").replaceAll("\n", "\r");
                vm.write("sh -c '" + quoted + "'; printf '\\036RESIZED=%s\\037' $?\r");
                sent = true;
            }
            const result = /\x1eRESIZED=(\d+)\x1f/.exec(output);
            if (result?.[1] === "0") return;
            if (result) throw Error(output.slice(-1000));
        }
    } finally {
        signal.removeEventListener("abort", abort);
        reader.releaseLock();
    }
}

export async function prepareBsdDisk(system: System, image: {kernel: string; disk: string; size: number; segmented?: boolean},
    persist: string, requested: number, overlay: Blob | undefined, cmdline: string, worker: boolean,
    signal: AbortSignal, progress: () => void) {
    const store = new IdbStore(persist);
    try {
        const meta = await store.meta();
        if (overlay && meta.uid) throw Error("The branch destination already has a disk.");
        const header = overlay && new DataView(await overlay.slice(0, 24).arrayBuffer());
        const original = header ? Number(header.getBigUint64(8, true)) : meta.httpCapacity ?? image.size;
        if (!Number.isSafeInteger(original) || original < image.size || original > 64 * 2 ** 30)
            throw Error("Invalid saved BSD disk capacity");
        const capacity = Math.max(original, requested);
        if (capacity === original) return {capacity, overlay};
        progress();
        const source = {kind: "http" as const, url: image.disk, cacheRanges: true, segmentedSize: image.segmented ? image.size : undefined};
        const base = await HttpBase.open(image.disk, {fetch: browserDiskFetch(image.disk, true, source.segmentedSize), prefetch: false});
        if (base.size !== image.size || meta.identity && meta.identity !== base.identity) throw Error("Saved disk image identity mismatch");
        if (!overlay && meta.uid) {
            const existing = await new CowDisk(paddedDiskBase(base, original), {store}).open({onMismatch: "refuse"});
            overlay = await existing.exportOverlay();
        }
        // Disk zero boots a clean maintenance OS. Disk one holds a temporary copy
        // of the user's root, so cancellation or a failed grow never publishes partial changes.
        const maintenance = await createKernelOn(webPlatform(new URL(image.kernel)), {
            kernel: image.kernel, initrd: null, worker, cpus: 1, memoryMiB: 512, cmdline: system === "netbsd" ? cmdline + " -s" : cmdline, vsock: true,
            disks: [source, {...source, capacity, overlay}], signal,
        });
        try {
            const run = system === "netbsd" ? netbsdMaintenance : runBsdMaintenance;
            await run(maintenance, resizeScript(system, capacity / 512),
                AbortSignal.any([signal, AbortSignal.timeout(1200000)]));
            const local = maintenance instanceof KernelInstance && maintenance.kernel.block.disks[1];
            const saved = maintenance instanceof WorkerKernel ? await maintenance.exportOverlay(1)
                : local instanceof CowDisk ? await local.exportOverlay() : undefined;
            if (!saved) throw Error("Could not save the resized BSD filesystem");
            const result = decodeKwsparse(await saved.arrayBuffer());
            if (result.size !== capacity) throw Error("Unexpected resized disk capacity");
            function* records(): Iterable<[number, Uint8Array]> {
                for (const [i, key] of result.indices.entries()) yield [key, result.block(i).slice()];
            }
            signal.throwIfAborted();
            await store.seed(records(), base.identity, {capacity, expected: meta});
        } finally {
            await maintenance.stop();
        }
        return {capacity, overlay: undefined};
    } finally {
        await store.close();
    }
}
