//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Byte streams: `Uint8Array` chunks, `ReadableStream` iteration and
//// `WritableStream` writers.

import gleam/javascript/promise.{type Promise}

/// A `Uint8Array`.
pub type Bytes

pub type ReadableStream

pub type WritableStream

pub type Writer

/// Calls `each` with every chunk, in order, until the stream ends or `each`
/// returns `False`, which cancels the rest (`for await ... break`). Rejects
/// when reading fails.
@external(javascript, "./stream_ffi.mjs", "for_each")
pub fn for_each(stream: ReadableStream, each: fn(Bytes) -> Bool) -> Promise(Nil)

/// `stream.getWriter()`.
@external(javascript, "./stream_ffi.mjs", "writer")
pub fn writer(stream: WritableStream) -> Writer

/// `writer.write(bytes)`.
@external(javascript, "./stream_ffi.mjs", "write")
pub fn write(writer: Writer, bytes: Bytes) -> Promise(Nil)

/// `writer.close()`.
@external(javascript, "./stream_ffi.mjs", "close")
pub fn close(writer: Writer) -> Promise(Nil)

/// The bytes as a bit array.
@external(javascript, "./stream_ffi.mjs", "to_bit_array")
pub fn to_bit_array(bytes: Bytes) -> BitArray

/// A whole-byte bit array as bytes.
@external(javascript, "./stream_ffi.mjs", "from_bit_array")
pub fn from_bit_array(bits: BitArray) -> Bytes

/// A readable stream the producer feeds: `enqueue` adds a chunk, `end`
/// closes it, and `cancelled` says whether the consumer gave up.
pub type Source

@external(javascript, "./stream_ffi.mjs", "source")
pub fn source() -> #(ReadableStream, Source)

@external(javascript, "./stream_ffi.mjs", "enqueue")
pub fn enqueue(source: Source, bytes: Bytes) -> Nil

@external(javascript, "./stream_ffi.mjs", "end")
pub fn end(source: Source) -> Nil

@external(javascript, "./stream_ffi.mjs", "cancelled")
pub fn cancelled(source: Source) -> Bool

/// Text as UTF-8 bytes.
pub fn encode_utf8(text: String) -> Bytes {
  from_bit_array(<<text:utf8>>)
}

/// `new TextDecoder().decode(bytes)`.
@external(javascript, "./stream_ffi.mjs", "decode_utf8")
pub fn decode_utf8(bytes: Bytes) -> String
