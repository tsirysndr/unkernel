//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Claims, stops and the alarm.

import cloudflare/container
import cloudflare/durable_object
import cloudflare/js
import cloudflare/sandbox.{BackupError} as directory
import gleam/dynamic.{type Dynamic}
import gleam/dynamic/decode
import gleam/int
import gleam/javascript/promise.{type Promise}
import gleam/json
import gleam/option.{type Option, None, Some}
import gleam/string
import unkernel_sandbox/config
import unkernel_sandbox/lease
import unkernel_sandbox/ref
import unkernel_sandbox/sandbox/activity
import unkernel_sandbox/sandbox/backup
import unkernel_sandbox/sandbox/start
import unkernel_sandbox/sandbox/state.{type Sandbox}

/// Launches the container and returns: the gateway's claim request times
/// out before a cold image pull ends, so terminals wait for readiness.
/// Returns `{}`, or `{ status, error }`.
pub fn claim(
  sandbox: Sandbox,
  seconds: Option(Int),
  image: Option(String),
  identity: Option(Dynamic),
) -> Promise(Dynamic) {
  let storage = sandbox.storage
  use _ <- promise.await(case image {
    Some(image) -> durable_object.put(storage, "image", dynamic.string(image))
    None -> promise.resolve(Nil)
  })
  use _ <- promise.await(case identity {
    Some(identity) -> durable_object.put(storage, "identity", identity)
    None -> promise.resolve(Nil)
  })
  use lease <- promise.await(lease.load(storage, seconds, True))
  case lease.deadline <= js.now() {
    True -> promise.resolve(refusal(429, "daily running time exhausted"))
    False -> {
      use _ <- promise.await(durable_object.delete(storage, "idle"))
      use launched <- promise.await(
        js.attempt(state.exclusive(sandbox, fn() { start.launch(sandbox) })),
      )
      case launched {
        Error(message) -> {
          state.note(
            sandbox,
            "unkernel: the container did not start: " <> message,
          )
          promise.resolve(refusal(503, "container start failed: " <> message))
        }
        Ok(_) -> {
          use _ <- promise.await(activity.touch(sandbox))
          promise.resolve(js.from_json(json.object([])))
        }
      }
    }
  }
}

fn refusal(status: Int, error: String) -> Dynamic {
  js.from_json(
    json.object([#("status", json.int(status)), #("error", json.string(error))]),
  )
}

/// Backs up /home and stops the container; a purge also drops the backup
/// and all state. An idle stop only saves resources: the sandbox stays
/// "running" for the gateway and starts again on the next connection.
pub fn stop(sandbox: Sandbox, purge: Bool, idle: Bool) -> Promise(Nil) {
  use <- state.exclusive(sandbox)
  let storage = sandbox.storage
  use previous <- promise.await(durable_object.get(storage, "home"))
  // Back up /home only after a complete start ("live"), so that a failed
  // restore never replaces the saved files with the image's. A container
  // from a whole-container snapshot holds the files too, and so does any
  // container while nothing is saved yet.
  use live <- promise.await(case previous {
    None -> promise.resolve(True)
    Some(_) -> {
      use live <- promise.await(durable_object.get(storage, "live"))
      case truthy(live) {
        True -> promise.resolve(True)
        False -> promise.map(durable_object.get(storage, "snapshot"), truthy)
      }
    }
  })
  use _ <- promise.await(
    case container.running(sandbox.container) && live && !purge {
      True -> save(sandbox, previous)
      False -> promise.resolve(Nil)
    },
  )
  use _ <- promise.await(case container.running(sandbox.container) {
    True -> container.destroy(sandbox.container)
    False -> promise.resolve(Nil)
  })
  use _ <- promise.await(
    durable_object.delete_many(storage, ["live", "tailnet"]),
  )
  use _ <- promise.await(case idle {
    True -> durable_object.put(storage, "idle", dynamic.bool(True))
    False -> durable_object.delete(storage, "idle")
  })
  ref.set(sandbox.ready, False)
  ref.set(sandbox.readying, None)
  case purge {
    False -> promise.resolve(Nil)
    True -> {
      use _ <- promise.await(case previous {
        Some(saved) -> drop(sandbox, saved, "backup delete: ")
        None -> promise.resolve(Nil)
      })
      durable_object.delete_all(storage)
    }
  }
}

fn truthy(value: Option(Dynamic)) -> Bool {
  case value {
    Some(value) -> js.truthy(value)
    None -> False
  }
}

/// Backs up /home, or keeps the whole container when that fails, so that
/// the user's files are never dropped.
fn save(sandbox: Sandbox, previous: Option(Dynamic)) -> Promise(Nil) {
  let storage = sandbox.storage
  let backed_up = {
    use _ <- promise.await(backup.ensure_shim(sandbox))
    use saved <- promise.await(backup.backup_home(sandbox))
    case saved {
      Error(BackupError(_, message)) -> js.reject(message)
      Ok(home) -> {
        use _ <- promise.await(durable_object.put(
          storage,
          "home",
          directory.record_to_dynamic(home),
        ))
        use _ <- promise.await(durable_object.delete(storage, "snapshot"))
        js.log(
          "/home backup "
          <> directory.record_id(home)
          <> ": "
          <> int.to_string(directory.record_size(home))
          <> " bytes",
        )
        case previous {
          Some(old) -> drop(sandbox, old, "old backup: ")
          None -> promise.resolve(Nil)
        }
      }
    }
  }
  use result <- promise.await(js.attempt(backed_up))
  case result {
    Ok(_) -> promise.resolve(Nil)
    Error(message) -> {
      js.log_error("/home backup failed: " <> message)
      let name = string.slice(durable_object.id(sandbox.state), 0, 32)
      let snapshot = {
        use snapshot <- promise.await(container.snapshot_container(
          sandbox.container,
          name,
        ))
        durable_object.put(storage, "snapshot", dynamic.string(snapshot.id))
      }
      use kept <- promise.await(js.attempt(snapshot))
      case kept {
        Ok(_) -> Nil
        Error(message) -> js.log_error("snapshot failed: " <> message)
      }
      |> promise.resolve
    }
  }
}

fn drop(sandbox: Sandbox, saved: Dynamic, context: String) -> Promise(Nil) {
  use result <- promise.map(directory.delete(
    sandbox.backups,
    directory.record_from_dynamic(saved),
  ))
  case result {
    Ok(_) -> Nil
    Error(BackupError(_, message)) -> js.log_error(context <> message)
  }
}

/// Keeps a running container past this Durable Object instance's life: the
/// inactivity timeout belongs to the instance that set it, so after an
/// eviction or a deploy the platform would stop the container about a minute
/// after the object goes idle, with no backup. Called from the constructor
/// and from every alarm.
pub fn resume(sandbox: Sandbox) -> Promise(Nil) {
  case container.running(sandbox.container) {
    False -> promise.resolve(Nil)
    True ->
      js.attempt(container.set_inactivity_timeout(
        sandbox.container,
        config.idle_ms + config.hour,
      ))
      |> promise.map(fn(_) { Nil })
  }
}

/// Stops the container at the daily deadline, or after `idle_ms` without
/// sessions; otherwise checks again within a minute.
pub fn alarm(sandbox: Sandbox) -> Promise(Nil) {
  case container.running(sandbox.container) {
    False -> promise.resolve(Nil)
    True -> {
      let storage = sandbox.storage
      use _ <- promise.await(resume(sandbox))
      use lease <- promise.await(lease.load(storage, None, False))
      let sessions = ref.get(sandbox.sessions)
      use idle <- promise.await(case sessions {
        0 -> {
          use active <- promise.map(durable_object.get_as(
            storage,
            "active",
            decode.int,
          ))
          js.now() - option.unwrap(active, 0) > config.idle_ms
        }
        _ -> promise.resolve(False)
      })
      case lease.deadline <= js.now(), idle {
        True, _ -> stop(sandbox, False, False)
        False, True -> stop(sandbox, False, True)
        False, False -> {
          use _ <- promise.await(case sessions > 0 {
            True -> durable_object.put(storage, "active", dynamic.int(js.now()))
            False -> promise.resolve(Nil)
          })
          durable_object.set_alarm(
            storage,
            int.min(js.now() + 60_000, lease.deadline),
          )
        }
      }
    }
  }
}
