//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// R2 buckets: the minimal object API.

import cloudflare/stream.{type ReadableStream}
import cloudflare/worker.{type Env}
import gleam/javascript/promise.{type Promise}
import gleam/option.{type Option}

pub type Bucket

/// An object with its metadata, and its body when read with `get`.
pub type Object

/// An R2 bucket binding, `env[name]`.
@external(javascript, "./r2_ffi.mjs", "bucket")
pub fn bucket(env: Env, name: String) -> Bucket

/// `bucket.get(key)`, or `None` when the object does not exist.
@external(javascript, "./r2_ffi.mjs", "get")
pub fn get(bucket: Bucket, key: String) -> Promise(Option(Object))

/// `bucket.head(key)`, or `None` when the object does not exist.
@external(javascript, "./r2_ffi.mjs", "head")
pub fn head(bucket: Bucket, key: String) -> Promise(Option(Object))

/// `bucket.put(key, text)`.
@external(javascript, "./r2_ffi.mjs", "put")
pub fn put(bucket: Bucket, key: String, text: String) -> Promise(Nil)

/// `bucket.delete(key)`.
@external(javascript, "./r2_ffi.mjs", "delete_")
pub fn delete(bucket: Bucket, key: String) -> Promise(Nil)

/// The body of an object read with `get`.
@external(javascript, "./r2_ffi.mjs", "body")
pub fn body(object: Object) -> ReadableStream

/// The object's size in bytes.
@external(javascript, "./r2_ffi.mjs", "size")
pub fn size(object: Object) -> Int
