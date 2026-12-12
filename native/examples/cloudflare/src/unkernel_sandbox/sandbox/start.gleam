//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Starting a container: from the current image with /home restored, or
//// once from a whole-container snapshot that then moves to a /home backup.

import cloudflare/container.{Image, Snapshot, StartOptions}
import cloudflare/durable_object
import cloudflare/js
import cloudflare/sandbox.{BackupError} as directory
import cloudflare/timer
import gleam/dynamic
import gleam/dynamic/decode
import gleam/javascript/promise.{type Promise}
import gleam/option.{type Option, None, Some}
import gleam/result
import gleam/string
import unkernel_sandbox/config
import unkernel_sandbox/ref
import unkernel_sandbox/sandbox/backup
import unkernel_sandbox/sandbox/state.{type Sandbox}
import unkernel_sandbox/sandbox/tailnet

/// Starts the container unless it runs; readiness continues in the
/// background (`watch`). Rejects when the container cannot start.
pub fn launch(sandbox: Sandbox) -> Promise(Nil) {
  case container.running(sandbox.container) {
    True -> {
      // After an eviction the running container needs a fresh probe.
      case ref.get(sandbox.readying) {
        None -> state.watch(sandbox, wait_ready(sandbox, False, True))
        Some(_) -> Nil
      }
      promise.resolve(Nil)
    }
    False -> {
      ref.set(sandbox.log, "")
      ref.set(sandbox.run, js.now())
      let storage = sandbox.storage
      use image <- promise.await(durable_object.get_as(
        storage,
        "image",
        decode.string,
      ))
      ref.set(sandbox.image, option.unwrap(image, "sandbox"))
      use legacy <- promise.await(durable_object.get_as(
        storage,
        "snapshot",
        decode.string,
      ))
      case legacy {
        Some(id) if id != "" -> {
          state.watch(sandbox, migrate(sandbox, id))
          promise.resolve(Nil)
        }
        _ ->
          case boot(sandbox, None) {
            Error(message) -> js.reject(message)
            Ok(_) -> {
              state.watch(sandbox, wait_ready(sandbox, True, True))
              promise.resolve(Nil)
            }
          }
      }
    }
  }
}

/// Starts a whole-container snapshot once to back up its /home, then the
/// current image with that /home. An expired snapshot starts the image.
fn migrate(sandbox: Sandbox, legacy: String) -> Promise(Nil) {
  let first = case boot(sandbox, Some(legacy)) {
    Error(message) -> promise.resolve(Error(message))
    Ok(_) -> js.attempt(wait_ready(sandbox, False, False))
  }
  use started <- promise.await(first)
  case started {
    Error(message) ->
      // Snapshots expire 30 days after their last restore.
      case string.contains(string.lowercase(message), "not found") {
        False -> js.reject(message)
        True -> {
          state.note(
            sandbox,
            "unkernel: your saved container has expired; starting from the image",
          )
          use _ <- promise.await(durable_object.delete(
            sandbox.storage,
            "snapshot",
          ))
          boot_and_wait(sandbox)
        }
      }
    Ok(_) -> {
      state.note(sandbox, "unkernel: moving your files to the current image")
      use _ <- promise.await(backup.ensure_shim(sandbox))
      use saved <- promise.await(backup.backup_home(sandbox))
      case saved {
        Error(BackupError(_, message)) -> js.reject(message)
        Ok(home) -> {
          use _ <- promise.await(durable_object.put(
            sandbox.storage,
            "home",
            directory.record_to_dynamic(home),
          ))
          use _ <- promise.await(durable_object.delete(
            sandbox.storage,
            "snapshot",
          ))
          use _ <- promise.await(container.destroy(sandbox.container))
          boot_and_wait(sandbox)
        }
      }
    }
  }
}

fn boot_and_wait(sandbox: Sandbox) -> Promise(Nil) {
  case boot(sandbox, None) {
    Error(message) -> js.reject(message)
    Ok(_) -> wait_ready(sandbox, True, True)
  }
}

/// Starts the container: from the image, or from a whole-container snapshot.
pub fn boot(sandbox: Sandbox, snapshot: Option(String)) -> Result(Nil, String) {
  ref.set(sandbox.ready, False)
  durable_object.wait_until(
    sandbox.state,
    durable_object.delete(sandbox.storage, "live"),
  )
  let image = ref.get(sandbox.image)
  let from = case snapshot {
    Some(_) -> " from your saved container"
    None -> ""
  }
  state.note(
    sandbox,
    "unkernel: starting a " <> sandbox.instance <> " container" <> from,
  )
  container.start(
    sandbox.container,
    StartOptions(
      source: case snapshot {
        Some(id) -> Snapshot(id)
        None -> Image(container.image(sandbox.container, image))
      },
      instance: config.instance_for(sandbox.instance, image),
      enable_internet: True,
      labels: [#("profile", image)],
    ),
  )
}

/// Probes until the container runs commands, restores /home if asked, then
/// opens it to sessions unless this is an intermediate start.
pub fn wait_ready(sandbox: Sandbox, restore: Bool, open: Bool) -> Promise(Nil) {
  ref.set(sandbox.ready, False)
  use _ <- promise.await(probe(sandbox, js.now() + 600_000))
  use home <- promise.await(case restore {
    True -> durable_object.get(sandbox.storage, "home")
    False -> promise.resolve(None)
  })
  // No session has started yet, so /home can be swapped in whole.
  use _ <- promise.await(case home {
    Some(saved) ->
      case js.truthy(saved) {
        True -> backup.restore_home(sandbox, saved)
        False -> promise.resolve(Nil)
      }
    None -> promise.resolve(Nil)
  })
  // The alarm backs up and stops an idle container; this is a backstop.
  use _ <- promise.await(container.set_inactivity_timeout(
    sandbox.container,
    config.idle_ms + config.hour,
  ))
  case open {
    False -> promise.resolve(Nil)
    True -> {
      // Durable: a restarted Durable Object must still back up this container.
      use _ <- promise.await(durable_object.put(
        sandbox.storage,
        "live",
        dynamic.bool(True),
      ))
      ref.set(sandbox.ready, True)
      state.note(sandbox, "unkernel: container ready")
      durable_object.wait_until(
        sandbox.state,
        js.attempt(tailnet.join(sandbox))
          |> promise.map(fn(joined) {
            case joined {
              Ok(_) -> Nil
              Error(message) -> js.log_error("tailnet: " <> message)
            }
          }),
      )
      promise.resolve(Nil)
    }
  }
}

fn probe(sandbox: Sandbox, deadline: Int) -> Promise(Nil) {
  let attempt =
    container.exec(sandbox.container, ["true"], container.exec_options())
    |> promise.await(container.exit_code)
  use result <- promise.await(js.attempt(attempt))
  case result {
    Ok(0) -> promise.resolve(Nil)
    Error(message) ->
      case !container.running(sandbox.container) || js.now() > deadline {
        True -> js.reject(message)
        False -> again(sandbox, deadline)
      }
    _ -> again(sandbox, deadline)
  }
}

fn again(sandbox: Sandbox, deadline: Int) -> Promise(Nil) {
  use _ <- promise.await(timer.sleep(500))
  probe(sandbox, deadline)
}

/// Whether the container became ready within `ms`; the gateway retries
/// otherwise.
pub fn ready_within(sandbox: Sandbox, ms: Int) -> Promise(Bool) {
  case ref.get(sandbox.ready) {
    True -> promise.resolve(True)
    False -> {
      use _ <- promise.await(
        js.attempt(state.exclusive(sandbox, fn() { launch(sandbox) })),
      )
      case ref.get(sandbox.readying) {
        None -> promise.resolve(ref.get(sandbox.ready))
        Some(readying) ->
          timer.race_timeout(
            js.attempt(readying) |> promise.map(result.is_ok),
            ms,
            False,
          )
      }
    }
  }
}
