//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Durable Objects: the object's state, its key-value and SQL storage,
//// alarms, and namespaces with their stubs.

import cloudflare/worker.{type Env, type Request, type Response}
import gleam/dynamic.{type Dynamic}
import gleam/dynamic/decode.{type Decoder}
import gleam/javascript/promise.{type Promise}
import gleam/option.{type Option, None, Some}

/// `DurableObjectState`, the `ctx` of a Durable Object.
pub type State

/// `ctx.storage`.
pub type Storage

/// `ctx.storage.sql`.
pub type SqlStorage

/// The cursor a SQL statement returns.
pub type Cursor

/// A `DurableObjectNamespace` binding.
pub type Namespace

/// A stub addressing one Durable Object.
pub type Stub

/// `ctx.storage`.
@external(javascript, "./durable_object_ffi.mjs", "storage")
pub fn storage(state: State) -> Storage

/// `ctx.id.toString()`.
@external(javascript, "./durable_object_ffi.mjs", "id")
pub fn id(state: State) -> String

/// `ctx.waitUntil(promise)`: keeps the object alive until it settles.
@external(javascript, "./durable_object_ffi.mjs", "wait_until")
pub fn wait_until(state: State, work: Promise(a)) -> Nil

/// `ctx.exports[name]`: a loopback binding to a class this Worker exports.
@external(javascript, "./durable_object_ffi.mjs", "export")
pub fn export(state: State, name: String) -> Dynamic

/// `storage.get(key)`, or `None` when it is unset.
@external(javascript, "./durable_object_ffi.mjs", "get")
pub fn get(storage: Storage, key: String) -> Promise(Option(Dynamic))

/// `storage.get(key)` decoded; `None` when unset or of another shape.
pub fn get_as(
  storage: Storage,
  key: String,
  decoder: Decoder(a),
) -> Promise(Option(a)) {
  use value <- promise.map(get(storage, key))
  case value {
    Some(value) ->
      case decode.run(value, decoder) {
        Ok(decoded) -> Some(decoded)
        Error(_) -> None
      }
    None -> None
  }
}

/// `storage.put(key, value)`.
@external(javascript, "./durable_object_ffi.mjs", "put")
pub fn put(storage: Storage, key: String, value: Dynamic) -> Promise(Nil)

/// `storage.delete(key)`.
@external(javascript, "./durable_object_ffi.mjs", "delete")
pub fn delete(storage: Storage, key: String) -> Promise(Nil)

/// `storage.delete(keys)`.
@external(javascript, "./durable_object_ffi.mjs", "delete_many")
pub fn delete_many(storage: Storage, keys: List(String)) -> Promise(Nil)

/// `storage.deleteAll()`.
@external(javascript, "./durable_object_ffi.mjs", "delete_all")
pub fn delete_all(storage: Storage) -> Promise(Nil)

/// `storage.getAlarm()`, in milliseconds since the epoch.
@external(javascript, "./durable_object_ffi.mjs", "get_alarm")
pub fn get_alarm(storage: Storage) -> Promise(Option(Int))

/// `storage.setAlarm(time)`.
@external(javascript, "./durable_object_ffi.mjs", "set_alarm")
pub fn set_alarm(storage: Storage, time: Int) -> Promise(Nil)

/// `storage.sql`.
@external(javascript, "./durable_object_ffi.mjs", "sql")
pub fn sql(storage: Storage) -> SqlStorage

/// `sql.exec(query, ...bindings)`.
@external(javascript, "./durable_object_ffi.mjs", "exec")
pub fn exec(sql: SqlStorage, query: String, bindings: List(Dynamic)) -> Cursor

/// The rows of a cursor, `cursor.toArray()`.
@external(javascript, "./durable_object_ffi.mjs", "to_array")
pub fn to_array(cursor: Cursor) -> List(Dynamic)

/// The single row of a cursor, `cursor.one()`.
@external(javascript, "./durable_object_ffi.mjs", "one")
pub fn one(cursor: Cursor) -> Dynamic

/// A namespace binding, `env[name]`.
@external(javascript, "./durable_object_ffi.mjs", "namespace")
pub fn namespace(env: Env, name: String) -> Namespace

/// `namespace.getByName(name)`.
@external(javascript, "./durable_object_ffi.mjs", "get_by_name")
pub fn get_by_name(namespace: Namespace, name: String) -> Stub

/// `stub.fetch(request)`.
@external(javascript, "./durable_object_ffi.mjs", "stub_fetch")
pub fn stub_fetch(stub: Stub, request: Request) -> Promise(Response)

/// An RPC call, `stub[method](...arguments)`.
@external(javascript, "./durable_object_ffi.mjs", "call")
pub fn call(
  stub: Stub,
  method: String,
  arguments: List(Dynamic),
) -> Promise(Dynamic)
