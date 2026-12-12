//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// A Sandbox Durable Object: its bindings and the state it keeps in memory.
//// Storage keys: `lease`, `image`, `identity`, `idle`, `live`, `active`,
//// `home` (the /home backup), `snapshot` (a whole-container snapshot from
//// before those backups) and `tailnet`.

import cloudflare/container.{type Container}
import cloudflare/durable_object.{type State, type Storage}
import cloudflare/js
import cloudflare/sandbox.{type DirectoryBackup} as directory
import cloudflare/worker.{type Env}
import gleam/javascript/promise.{type Promise}
import gleam/option.{type Option, None, Some}
import unkernel_sandbox/ref.{type Ref}

pub type Sandbox {
  Sandbox(
    state: State,
    env: Env,
    storage: Storage,
    container: Container,
    backups: DirectoryBackup,
    /// The instance type, `INSTANCE`.
    instance: String,
    /// Open WebSocket sessions.
    sessions: Ref(Int),
    /// The boot log of the current run.
    log: Ref(String),
    /// When the current run started.
    run: Ref(Int),
    /// Starts, stops and snapshots run one at a time, in order.
    queue: Ref(Promise(Nil)),
    /// Whether the container is open to sessions.
    ready: Ref(Bool),
    /// The start in progress, until it fails.
    readying: Ref(Option(Promise(Nil))),
    /// The image of the running container.
    image: Ref(String),
    /// The guest monitor's sampling script (native/crates/api/src/monitor.sh).
    monitor: String,
  )
}

pub fn new(state: State, env: Env, monitor: String) -> Sandbox {
  let container = container.from_state(state)
  let instance = option.unwrap(worker.env_string(env, "INSTANCE"), "")
  Sandbox(
    state:,
    env:,
    storage: durable_object.storage(state),
    container:,
    backups: directory.directory_backup(
      container,
      durable_object.export(state, "DirectoryBackupGateway"),
      "BACKUPS",
      instance <> "/",
    ),
    instance:,
    sessions: ref.new(0),
    log: ref.new(""),
    run: ref.new(js.now()),
    queue: ref.new(promise.resolve(Nil)),
    ready: ref.new(False),
    readying: ref.new(None),
    image: ref.new(""),
    monitor:,
  )
}

/// Appends a line to the boot log and the Worker log.
pub fn note(sandbox: Sandbox, line: String) -> Nil {
  ref.update(sandbox.log, fn(log) { log <> line <> "\r\n" })
  js.log(line)
}

/// Runs `operation` after the previous one settles, so that a stop never
/// races a start.
pub fn exclusive(
  sandbox: Sandbox,
  operation: fn() -> Promise(a),
) -> Promise(a) {
  let result = promise.await(ref.get(sandbox.queue), fn(_) { operation() })
  ref.set(
    sandbox.queue,
    result |> promise.map(fn(_) { Nil }) |> promise.rescue(fn(_) { Nil }),
  )
  result
}

/// Records a start in progress; a failure clears it and goes to the log.
pub fn watch(sandbox: Sandbox, readying: Promise(Nil)) -> Nil {
  ref.set(sandbox.readying, Some(readying))
  durable_object.wait_until(
    sandbox.state,
    js.attempt(readying)
      |> promise.map(fn(result) {
        case result {
          Ok(_) -> Nil
          Error(message) -> {
            case ref.get(sandbox.readying) {
              Some(current) ->
                case js.same(current, readying) {
                  True -> ref.set(sandbox.readying, None)
                  False -> Nil
                }
              None -> Nil
            }
            note(sandbox, "unkernel: the container did not start: " <> message)
          }
        }
      }),
  )
}
