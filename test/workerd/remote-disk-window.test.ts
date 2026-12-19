// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { expect, test } from "bun:test";
import { RemoteDisk } from "../../js/workerd/remote-disk.js";

test("workerd pipelines reads and drains them before a write and flush", async () => {
	let receiver: ReadableStreamDefaultController<Uint8Array>;
	let offsets: number[] = [];
	const ops: number[] = [];
	const gate = Promise.withResolvers<void>();
	const socket = {
		readable: new ReadableStream<Uint8Array>({
			start(c) {
				receiver = c;
			},
		}),
		writable: new WritableStream<Uint8Array>({
			write(frame) {
				if (frame.length === 9) {
					const hello = new Uint8Array(17);
					hello.set(new TextEncoder().encode("UKDISK01"));
					new DataView(hello.buffer).setBigUint64(9, 4096n);
					receiver.enqueue(hello);
					return;
				}
				const op = frame[0];
				ops.push(op);
				if (op === 1 && ops.length <= 4) {
					offsets.push(Number(new DataView(frame.buffer).getBigUint64(1)));
					if (offsets.length === 4) gate.resolve();
				} else {
					receiver.enqueue(op === 1 ? Uint8Array.of(0, 42) : Uint8Array.of(0));
				}
			},
		}),
		closed: Promise.resolve(),
		close: async () => {},
	};
	const disk = await RemoteDisk.open({ connect: () => socket }, "ukdisk://test:123", true);
	const device = disk.asWritableDevice();
	const reads = [0, 1, 2, 3].map((i) => disk.read(i, 1));
	const write = device.write(0, [Uint8Array.of(42)]);
	const flush = device.flush();
	const after = disk.read(0, 1);
	await gate.promise;
	expect(ops).toEqual([1, 1, 1, 1]);
	for (const offset of offsets) receiver!.enqueue(Uint8Array.of(0, offset));
	expect((await Promise.all(reads)).map((x) => x[0])).toEqual([0, 1, 2, 3]);
	await Promise.all([write, flush]);
	expect((await after)[0]).toBe(42);
	expect(ops).toEqual([1, 1, 1, 1, 2, 3, 1]);
	await disk.close();
});
