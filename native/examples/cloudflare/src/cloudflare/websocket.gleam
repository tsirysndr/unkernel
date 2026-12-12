//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// WebSockets: `WebSocketPair` with the accepted (non-hibernating) API.

import cloudflare/stream.{type Bytes}
import gleam/option.{type Option}

pub type WebSocket

/// A received message: text, or binary data as bytes.
pub type Message {
  Text(String)
  Binary(Bytes)
}

/// `new WebSocketPair()`, as the client end (for the response) and the
/// server end (for this side).
@external(javascript, "./websocket_ffi.mjs", "pair")
pub fn pair() -> #(WebSocket, WebSocket)

/// `socket.accept()`.
@external(javascript, "./websocket_ffi.mjs", "accept")
pub fn accept(socket: WebSocket) -> Nil

/// Receive binary messages as `ArrayBuffer`s (`binaryType = "arraybuffer"`).
@external(javascript, "./websocket_ffi.mjs", "binary_array_buffer")
pub fn binary_array_buffer(socket: WebSocket) -> Nil

/// Sends a text message.
@external(javascript, "./websocket_ffi.mjs", "send")
pub fn send_text(socket: WebSocket, text: String) -> Nil

/// Sends a binary message.
@external(javascript, "./websocket_ffi.mjs", "send")
pub fn send_bytes(socket: WebSocket, bytes: Bytes) -> Nil

/// `socket.close(code, reason)`; no reason when `None`.
@external(javascript, "./websocket_ffi.mjs", "close")
pub fn close(socket: WebSocket, code: Int, reason: Option(String)) -> Nil

/// Calls `handle` for each message.
@external(javascript, "./websocket_ffi.mjs", "on_message")
pub fn on_message(socket: WebSocket, handle: fn(Message) -> Nil) -> Nil

/// Calls `handle` when the socket closes.
@external(javascript, "./websocket_ffi.mjs", "on_close")
pub fn on_close(socket: WebSocket, handle: fn() -> Nil) -> Nil

/// Calls `handle` when the socket fails.
@external(javascript, "./websocket_ffi.mjs", "on_error")
pub fn on_error(socket: WebSocket, handle: fn() -> Nil) -> Nil
