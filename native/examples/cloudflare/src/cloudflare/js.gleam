//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// JavaScript values and runtime helpers shared by the Cloudflare bindings:
//// plain objects, truthiness, `Number` coercion, UTF-16 string operations,
//// errors, the clock and the console.

import gleam/dynamic.{type Dynamic}
import gleam/javascript/promise.{type Promise}
import gleam/json.{type Json}
import gleam/option.{type Option}

/// Builds a plain JavaScript object from its entries, in order.
@external(javascript, "./js_ffi.mjs", "object")
pub fn object(entries: List(#(String, Dynamic))) -> Dynamic

/// Converts a JSON value into the equivalent plain JavaScript value.
pub fn from_json(value: Json) -> Dynamic {
  parse_json(json.to_string(value))
}

@external(javascript, "./js_ffi.mjs", "parse_json")
fn parse_json(text: String) -> Dynamic

/// `{...first, ...second}`: the second object's properties win.
@external(javascript, "./js_ffi.mjs", "merge")
pub fn merge(first: Dynamic, second: Dynamic) -> Dynamic

/// JavaScript truthiness, `!!value`.
@external(javascript, "./js_ffi.mjs", "truthy")
pub fn truthy(value: Dynamic) -> Bool

/// Strict identity, `a === b`.
@external(javascript, "./js_ffi.mjs", "same")
pub fn same(a: a, b: a) -> Bool

/// Treats a value as another type without conversion.
@external(javascript, "./js_ffi.mjs", "identity")
pub fn coerce(value: a) -> b

/// `String(error?.message)`: the message of a thrown value.
@external(javascript, "./js_ffi.mjs", "error_message")
pub fn error_message(error: Dynamic) -> String

/// A promise rejected with `new Error(message)`.
@external(javascript, "./js_ffi.mjs", "reject")
pub fn reject(message: String) -> Promise(a)

/// Settles a promise as a result instead of rejecting.
pub fn attempt(work: Promise(a)) -> Promise(Result(a, String)) {
  work
  |> promise.map(Ok)
  |> promise.rescue(fn(error) { Error(error_message(error)) })
}

/// `Number(value ?? null)`, which can be `NaN`.
@external(javascript, "./js_ffi.mjs", "number")
pub fn number(value: Option(String)) -> Float

/// `Number(value ?? null) || fallback`.
@external(javascript, "./js_ffi.mjs", "number_or")
pub fn number_or(value: Option(String), fallback: Float) -> Float

/// `Number(value ?? null)` when it is a safe integer.
@external(javascript, "./js_ffi.mjs", "safe_integer")
pub fn safe_integer(value: Option(String)) -> Result(Int, Nil)

/// The length of a string in UTF-16 code units, `string.length`.
@external(javascript, "./js_ffi.mjs", "length")
pub fn length(text: String) -> Int

/// `string.slice(start)`, in UTF-16 code units; negative counts from the end.
@external(javascript, "./js_ffi.mjs", "slice_from")
pub fn slice_from(text: String, start: Int) -> String

/// Milliseconds since the epoch, `Date.now()`.
@external(javascript, "./js_ffi.mjs", "now")
pub fn now() -> Int

/// `crypto.randomUUID()`.
@external(javascript, "./js_ffi.mjs", "random_uuid")
pub fn random_uuid() -> String

/// `console.log`.
@external(javascript, "./js_ffi.mjs", "log")
pub fn log(message: String) -> Nil

/// `console.error`.
@external(javascript, "./js_ffi.mjs", "log_error")
pub fn log_error(message: String) -> Nil
