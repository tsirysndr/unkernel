// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Option$isSome, Option$Some$0 } from "../../gleam_stdlib/gleam/option.mjs";
import { Message$Text, Message$Binary } from "./websocket.mjs";

export function pair() {
	const [client, server] = Object.values(new WebSocketPair());
	return [client, server];
}
export const accept = socket => { socket.accept(); };
export const binary_array_buffer = socket => { socket.binaryType = "arraybuffer"; };
export const send = (socket, data) => { socket.send(data); };
export function close(socket, code, reason) {
	if (Option$isSome(reason)) socket.close(code, Option$Some$0(reason));
	else socket.close(code);
}
export function on_message(socket, handle) {
	socket.addEventListener("message", ({ data }) =>
		handle(typeof data === "string" ? Message$Text(data) : Message$Binary(new Uint8Array(data))));
}
export const on_close = (socket, handle) => { socket.addEventListener("close", () => handle()); };
export const on_error = (socket, handle) => { socket.addEventListener("error", () => handle()); };
