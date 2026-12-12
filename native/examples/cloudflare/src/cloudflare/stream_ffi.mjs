// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { BitArray } from "../gleam.mjs";

export async function for_each(stream, each) {
	for await (const chunk of stream) if (!each(chunk)) break;
}
export const writer = stream => stream.getWriter();
export const write = (writer, bytes) => writer.write(bytes);
export const close = writer => writer.close();
export const to_bit_array = bytes => new BitArray(new Uint8Array(bytes));
export function from_bit_array(bits) {
	const raw = bits.rawBuffer;
	return new Uint8Array(raw.buffer, raw.byteOffset, bits.byteSize);
}
export const decode_utf8 = bytes => new TextDecoder().decode(bytes);
export function source() {
	const s = { controller: undefined, cancelled: false };
	const stream = new ReadableStream({ start(c) { s.controller = c; }, cancel() { s.cancelled = true; } });
	return [stream, s];
}
export function enqueue(s, bytes) {
	if (s.cancelled) return;
	try { s.controller.enqueue(bytes); } catch { s.cancelled = true; }
}
export function end(s) {
	if (s.cancelled) return;
	s.cancelled = true;
	try { s.controller.close(); } catch {}
}
export const cancelled = s => s.cancelled;
