//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The /home backup in R2: the helper it needs, backing up and restoring.

import cloudflare/container.{
  ExecOptions, StderrIgnore, StdinStream, StdoutIgnore,
}
import cloudflare/durable_object
import cloudflare/js
import cloudflare/r2
import cloudflare/sandbox.{type BackupError, type Record, BackupError} as directory
import gleam/dynamic.{type Dynamic}
import gleam/javascript/promise.{type Promise}
import gleam/option.{None, Some}
import unkernel_sandbox/config
import unkernel_sandbox/sandbox/state.{type Sandbox}

/// Installs `sandbox-shim` from R2 into a container whose image lacks it.
pub fn ensure_shim(sandbox: Sandbox) -> Promise(Nil) {
  let container = sandbox.container
  use probe <- promise.await(container.exec(
    container,
    ["test", "-x", config.shim],
    container.exec_options(),
  ))
  use code <- promise.await(container.exit_code(probe))
  case code {
    0 -> promise.resolve(Nil)
    _ -> {
      use object <- promise.await(r2.get(
        r2.bucket(sandbox.env, "BACKUPS"),
        config.shim_object,
      ))
      case object {
        None -> js.reject("sandbox-shim is missing from R2")
        Some(object) -> {
          let options =
            ExecOptions(
              ..container.exec_options(),
              stdin: Some(StdinStream(r2.body(object))),
              stdout: Some(StdoutIgnore),
              stderr: Some(StderrIgnore),
            )
          let command = [
            "sh", "-c",
            "cat > \"$1.new\" && chmod 755 \"$1.new\" && mv \"$1.new\" \"$1\"",
            "install-shim", config.shim,
          ]
          use copy <- promise.await(container.exec(container, command, options))
          use code <- promise.await(container.exit_code(copy))
          case code {
            0 -> promise.resolve(Nil)
            _ -> js.reject("could not install sandbox-shim")
          }
        }
      }
    }
  }
}

/// Backs up /home, without the user's cache.
pub fn backup_home(sandbox: Sandbox) -> Promise(Result(Record, BackupError)) {
  directory.backup(sandbox.backups, "/home", durable_object.id(sandbox.state), [
    "user/.cache/",
  ])
}

/// Replaces /home with a saved backup. A backup that is gone leaves the
/// image's /home and forgets it; other failures reject.
pub fn restore_home(sandbox: Sandbox, saved: Dynamic) -> Promise(Nil) {
  state.note(sandbox, "unkernel: restoring your files")
  use result <- promise.await(directory.restore(
    sandbox.backups,
    directory.record_from_dynamic(saved),
  ))
  case result {
    Ok(_) -> promise.resolve(Nil)
    Error(BackupError(Some("BACKUP_NOT_FOUND"), _)) -> {
      state.note(
        sandbox,
        "unkernel: your saved files are gone; starting with a new home directory",
      )
      durable_object.delete(sandbox.storage, "home")
    }
    Error(BackupError(_, message)) -> js.reject(message)
  }
}
