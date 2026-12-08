// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { CowDisk } from "../core/block.ts";
import type { DiskBase, OverlayStore, StoreIndex } from "../core/block.ts";

// The subset of DurableObjectStorage used here. One object owns one writable disk.
interface Storage {
	sql: { exec<T extends Record<string, string | number | ArrayBuffer>>(query: string, ...bindings: (string | number | ArrayBuffer)[]): Iterable<T> };
	transactionSync<T>(callback: () => T): T;
	sync(): Promise<void>;
}

/** Mount once per sandbox object. Pin the immutable base image by content digest. */
export async function openSqliteDisk(storage: Storage, base: DiskBase): Promise<CowDisk> {
	if (!base.identity) throw new Error("a persistent disk needs a base image identity");
	const sql = storage.sql;
	const store: OverlayStore = {
		async open(identity): Promise<StoreIndex> {
			return storage.transactionSync(() => {
				sql.exec("CREATE TABLE IF NOT EXISTS disk_meta (id INTEGER PRIMARY KEY CHECK (id = 1), base TEXT NOT NULL, bytes INTEGER NOT NULL, uid TEXT NOT NULL, gen INTEGER NOT NULL)");
				sql.exec("CREATE TABLE IF NOT EXISTS disk_blocks (block INTEGER PRIMARY KEY, data BLOB NOT NULL)");
				sql.exec("INSERT OR IGNORE INTO disk_meta VALUES (1, ?, ?, ?, 0)", identity, base.size, crypto.randomUUID());
				const [meta] = sql.exec<{ base: string; bytes: number; uid: string; gen: number }>("SELECT base, bytes, uid, gen FROM disk_meta WHERE id = 1");
				if (!meta || meta.base !== identity || meta.bytes !== base.size) throw new Error("saved disk belongs to a different base image or size");
				const keys = new Set<number>();
				for (const row of sql.exec<{ block: number }>("SELECT block FROM disk_blocks")) keys.add(row.block);
				return { keys, initialized: true, uid: meta.uid, gen: meta.gen };
			});
		},
		async getBlocks(blocks) {
			const records = new Map<number, Uint8Array>();
			for (const block of blocks) {
				for (const row of sql.exec<{ data: ArrayBuffer }>("SELECT data FROM disk_blocks WHERE block = ?", block)) {
					records.set(block, new Uint8Array(row.data));
				}
			}
			return records;
		},
		async save(puts, dels, meta) {
			storage.transactionSync(() => {
				for (const [index, bytes] of puts) {
					sql.exec("INSERT OR REPLACE INTO disk_blocks VALUES (?, ?)", index, bytes.slice().buffer);
				}
				for (const index of dels) sql.exec("DELETE FROM disk_blocks WHERE block = ?", index);
				if (meta) sql.exec("UPDATE disk_meta SET gen = ? WHERE id = 1", meta.gen);
			});
			await storage.sync();
		},
		async clear() {
			storage.transactionSync(() => {
				sql.exec("DELETE FROM disk_blocks");
				sql.exec("UPDATE disk_meta SET uid = ?, gen = 0 WHERE id = 1", crypto.randomUUID());
			});
			await storage.sync();
			disk.adoptStore(await store.open(base.identity!), base.identity!);
		},
	};
	const disk = new CowDisk(base, { store });
	return disk.open({ onMismatch: "refuse" });
}
