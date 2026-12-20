// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Pooya Parsa <pooya@pi0.io>
// The browser device kinds (core/devices.ts): the persistent "data" disk
// in IndexedDB or OPFS and "http" disks whose overlay is saved in IndexedDB
// (`persist`; a readOnly one has no overlay). Used by the web platform on
// the page's thread and by the kernel worker (web-worker-entry.ts);
// IndexedDB exists in both, an OPFS data disk only in the worker.
//
// "data" behaves like the page's attachDataDisk() (web/src/data.ts) once
// the caller has decided the mode: "persistent" opens the store (seeding
// it from the template on first use), and a store that cannot be used (a
// saved disk of another format, IndexedDB or OPFS refusing, an OPFS disk
// another worker still holds) gives a fresh disk in memory with a notice
// saying why; nothing is cleared. The one-tab lock is the caller's: it
// passes mode "snapshot" when another tab holds it (IndexedDB only; with
// OPFS it attaches no data disk then).

import { BaseDisk, CowDisk, paddedDiskBase, HttpBase } from "../core/block.ts";
import { bundledBoot } from "../core/kernel.ts";
import { coreDevices, extendDevices, type DataDiskSpec, type DeviceContext, type DeviceRegistry, type HttpDiskSpec } from "../core/devices.ts";
import { IdbStore, openDataDisk } from "./disk.ts";
import { decodeKwsparse } from "../core/kwsparse.ts";
import { browserDiskFetch } from "./range-cache.ts";

// Some BSD disk drivers acknowledge sync without sending a host flush.
class WriteThroughDisk extends CowDisk {
	override async write(off: number, views: Uint8Array[]) {
		await super.write(off, views);
		await this.flush();
	}

	override async writeZeroes(off: number, len: number) {
		await super.writeZeroes(off, len);
		await this.flush();
	}
}

export const webDevices: DeviceRegistry = extendDevices(coreDevices, {
	disks: {
		async http(spec: HttpDiskSpec, ctx: DeviceContext) {
			const opts = { chunkSize: spec.chunkSize, prefetch: spec.prefetch, parallelRanges: spec.parallelRanges,
				fetch: browserDiskFetch(spec.url, spec.cacheRanges, spec.segmentedSize, spec.sharedSources), ignoreValidator: spec.ignoreValidator, cacheTurns: spec.cacheTurns ?? true, log: ctx.log };
			if (spec.readOnly) return new BaseDisk(await HttpBase.open(spec.url, { ...opts, strict: true }));
			const published = await HttpBase.open(spec.url, opts);
			const base = paddedDiskBase(published, spec.capacity);
			const store = spec.persist && typeof indexedDB !== "undefined" ? new IdbStore(spec.persist, { log: ctx.log }) : null;
			if (spec.writeThrough && !store) throw new Error("Persistent disk storage is unavailable");
			const Disk = spec.writeThrough ? WriteThroughDisk : CowDisk;
			const options = { onMismatch: spec.onMismatch ?? "clear" };
			const disk = await new Disk(base, { store, log: ctx.log, onError: (e) => ctx.onDiskError(ctx.index, e) }).open(options);
			if (spec.overlay) {
				const image = decodeKwsparse(await spec.overlay.arrayBuffer());
				if (disk.stored.size || image.size < published.size || image.size > disk.size || image.blockSize !== 4096) throw new Error("incompatible branch overlay");
				if (store) {
					// IndexedDB clones the backing buffer of a typed-array view.
					// Store each block on its own buffer, never the whole image per row.
					const records = function* (): Iterable<[number, Uint8Array]> {
						for (const [i, key] of image.indices.entries()) yield [key, image.block(i).slice()];
					};
					await store.seed(records(), base.identity ?? "", {capacity: disk.size});
					await disk.open(options);
				} else {
					for (const [i, block] of image.indices.entries()) await disk.write(block * image.blockSize, [image.block(i)]);
				}
			}
			return disk;
		},
		async data(spec: DataDiskSpec, ctx: DeviceContext) {
			const template = spec.template === "bundled" ? bundledBoot(ctx.module).datadisk : spec.template;
			if (!template) throw new Error("no template (the kernel has no unkernel.datadisk section)");
			const common = { template, name: spec.name, version: spec.version, size: spec.size, log: ctx.log };
			const opfs = spec.backend === "opfs";
			if (spec.mode === "snapshot") {
				if (opfs) throw new Error("the OPFS data disk has no snapshot mode");
				return openDataDisk({ ...common, mode: "snapshot", snapshotLimit: spec.snapshotLimit });
			}
			try {
				return await openDataDisk({ ...common, backend: opfs ? "opfs" : "idb", onError: (e) => ctx.onDiskError(ctx.index, e) });
			} catch (e) {
				if (spec.requirePersistent) throw e;
				const err = e as Error;
				ctx.log(`[host] data disk: not attached persistently: ${err.name}: ${err.message}`);
				// Memory only, from the template (never a copy of an OPFS disk: that is the other holder's).
				const disk = await openDataDisk({ ...common, mode: "snapshot", snapshotLimit: opfs ? -1 : 0 });
				const why = err.name === "DataDiskFormatError" || err.name === "DiskInUseError" || err.name === "OpfsUnavailableError" ? err.message
					: `${opfs ? "OPFS" : "IndexedDB"} failed (${err.name}: ${err.message})`;
				disk.notice = `${why}; this tab's /data is a fresh disk in memory (changes are not saved)`;
				return disk;
			}
		},
	},
});
