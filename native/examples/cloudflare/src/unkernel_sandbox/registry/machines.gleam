//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The Registry's SQL tables: this worker's identity (`node`) and the
//// owners' sandboxes (`machines`).

import cloudflare/durable_object.{type SqlStorage}
import cloudflare/js
import gleam/dynamic
import gleam/dynamic/decode
import gleam/list
import gleam/option.{type Option, None}
import gleam/string

pub type Machine {
  /// `instance` is the public instance ID, `None` after a delete; `id`
  /// names the Sandbox Durable Object.
  Machine(owner: String, id: String, instance: Option(String), guest: String)
}

/// A value safe inside the SQL default: lower-case letters, digits, `-`.
pub fn sanitize(text: String) -> String {
  string.to_graphemes(text)
  |> list.filter(fn(c) {
    string.contains("abcdefghijklmnopqrstuvwxyz0123456789-", c)
  })
  |> string.concat
}

/// An ID without dashes, from `crypto.randomUUID()`.
pub fn random_id() -> String {
  string.replace(js.random_uuid(), "-", "")
}

/// Creates or upgrades the tables; older rows take `instance` as guest.
pub fn setup(sql: SqlStorage, instance: String) -> Nil {
  let exec = fn(query, bindings) {
    let _ = durable_object.exec(sql, query, bindings)
    Nil
  }
  exec(
    "CREATE TABLE IF NOT EXISTS node (slot INTEGER PRIMARY KEY, id TEXT NOT NULL)",
    [],
  )
  exec("INSERT OR IGNORE INTO node VALUES (1, ?)", [dynamic.string(random_id())])
  exec(
    "CREATE TABLE IF NOT EXISTS machines (owner TEXT PRIMARY KEY, id TEXT UNIQUE NOT NULL, instance TEXT UNIQUE)",
    [],
  )
  let has_guest =
    durable_object.exec(sql, "PRAGMA table_info(machines)", [])
    |> durable_object.to_array
    |> list.any(fn(column) {
      decode.run(column, decode.at(["name"], decode.string)) == Ok("guest")
    })
  case has_guest {
    True -> Nil
    False ->
      exec(
        "ALTER TABLE machines ADD COLUMN guest TEXT NOT NULL DEFAULT '"
          <> sanitize(instance)
          <> "'",
        [],
      )
  }
}

/// This worker's identity.
pub fn node(sql: SqlStorage) -> String {
  let row =
    durable_object.one(
      durable_object.exec(sql, "SELECT id FROM node WHERE slot = 1", []),
    )
  let assert Ok(id) = decode.run(row, decode.at(["id"], decode.string))
  id
}

/// Sandboxes with an instance, which count against the slots.
pub fn used(sql: SqlStorage) -> Int {
  let query = "SELECT count(*) AS n FROM machines WHERE instance IS NOT NULL"
  let row = durable_object.one(durable_object.exec(sql, query, []))
  let assert Ok(n) = decode.run(row, decode.at(["n"], decode.int))
  n
}

/// Every owner with a row.
pub fn owners(sql: SqlStorage) -> List(String) {
  durable_object.exec(sql, "SELECT owner FROM machines", [])
  |> durable_object.to_array
  |> list.filter_map(fn(row) {
    decode.run(row, decode.at(["owner"], decode.string))
  })
}

fn decoder() -> decode.Decoder(Machine) {
  use owner <- decode.field("owner", decode.string)
  use id <- decode.field("id", decode.string)
  use instance <- decode.field("instance", decode.optional(decode.string))
  use guest <- decode.field("guest", decode.string)
  decode.success(Machine(owner, id, instance, guest))
}

fn first(query: String, sql: SqlStorage, value: String) -> Option(Machine) {
  case
    durable_object.to_array(
      durable_object.exec(sql, query, [dynamic.string(value)]),
    )
  {
    [row, ..] -> decode.run(row, decoder()) |> option.from_result
    [] -> None
  }
}

pub fn by_owner(sql: SqlStorage, owner: String) -> Option(Machine) {
  first("SELECT * FROM machines WHERE owner = ?", sql, owner)
}

pub fn by_instance(sql: SqlStorage, instance: String) -> Option(Machine) {
  first("SELECT * FROM machines WHERE instance = ?", sql, instance)
}

/// Adds an owner's sandbox, or gives an existing row its new instance.
pub fn insert(sql: SqlStorage, machine: Machine) -> Nil {
  let query =
    "INSERT INTO machines(owner,id,instance,guest) VALUES(?,?,?,?) ON CONFLICT(owner) DO UPDATE SET instance=excluded.instance"
  let instance = option.unwrap(machine.instance, "")
  let bindings =
    [machine.owner, machine.id, instance, machine.guest]
    |> list.map(dynamic.string)
  let _ = durable_object.exec(sql, query, bindings)
  Nil
}

/// Forgets a sandbox (purge).
pub fn delete(sql: SqlStorage, instance: String) -> Nil {
  let _ =
    durable_object.exec(sql, "DELETE FROM machines WHERE instance = ?", [
      dynamic.string(instance),
    ])
  Nil
}

/// Keeps the owner's row without an instance (delete): /home stays saved.
pub fn release(sql: SqlStorage, instance: String) -> Nil {
  let query = "UPDATE machines SET instance = NULL WHERE instance = ?"
  let _ = durable_object.exec(sql, query, [dynamic.string(instance)])
  Nil
}
