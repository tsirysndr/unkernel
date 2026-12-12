//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// `@cloudflare/sandbox`: directory backups to R2. The Worker must re-export
//// `DirectoryBackupGateway` from its main module, and the image must carry
//// `sandbox-shim`.

import cloudflare/container.{type Container}
import cloudflare/js
import gleam/dynamic.{type Dynamic}
import gleam/javascript/promise.{type Promise}
import gleam/option.{type Option}

pub type DirectoryBackup

/// A saved directory, `DirectoryBackupRecord`: keep it to restore or delete
/// the backup.
pub type Record

/// A failed backup operation: the `SandboxBackupError` code when it is one
/// (`BACKUP_NOT_FOUND`, `BACKUP_INTEGRITY`, `BACKUP_TRANSFER`), and the
/// message.
pub type BackupError {
  BackupError(code: Option(String), message: String)
}

/// `new DirectoryBackup(container, gateway, { binding, prefix })`, where the
/// gateway is `ctx.exports.DirectoryBackupGateway`.
@external(javascript, "./sandbox_ffi.mjs", "directory_backup")
pub fn directory_backup(
  container: Container,
  gateway: Dynamic,
  binding: String,
  prefix: String,
) -> DirectoryBackup

/// `backups.backup({ dir, name, exclude })`.
@external(javascript, "./sandbox_ffi.mjs", "backup")
pub fn backup(
  backups: DirectoryBackup,
  dir: String,
  name: String,
  exclude: List(String),
) -> Promise(Result(Record, BackupError))

/// `backups.restore(record)`: replaces the record's directory.
@external(javascript, "./sandbox_ffi.mjs", "restore")
pub fn restore(
  backups: DirectoryBackup,
  record: Record,
) -> Promise(Result(Nil, BackupError))

/// `backups.delete(record)`.
@external(javascript, "./sandbox_ffi.mjs", "delete_")
pub fn delete(
  backups: DirectoryBackup,
  record: Record,
) -> Promise(Result(Nil, BackupError))

/// The backup's ID.
@external(javascript, "./sandbox_ffi.mjs", "record_id")
pub fn record_id(record: Record) -> String

/// The stored bytes.
@external(javascript, "./sandbox_ffi.mjs", "record_size")
pub fn record_size(record: Record) -> Int

/// The record as a storable value.
pub fn record_to_dynamic(record: Record) -> Dynamic {
  js.coerce(record)
}

/// A record read back from storage.
pub fn record_from_dynamic(value: Dynamic) -> Record {
  js.coerce(value)
}
