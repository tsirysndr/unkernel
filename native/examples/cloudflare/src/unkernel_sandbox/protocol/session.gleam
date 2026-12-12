//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// A guest process behind a WebSocket, counted as a session until the
//// socket closes.

import cloudflare/abort.{type Controller}
import cloudflare/container.{type Process}
import cloudflare/durable_object
import cloudflare/js
import cloudflare/stream.{type Writer}
import cloudflare/websocket.{type WebSocket}
import gleam/javascript/promise
import unkernel_sandbox/ref
import unkernel_sandbox/sandbox/activity
import unkernel_sandbox/sandbox/state.{type Sandbox}

pub type Session {
  Session(client: WebSocket, server: WebSocket, close: fn() -> Nil)
}

/// Accepts a socket pair for the process. Closing the socket kills the
/// process unless it exited, and records activity.
pub fn open(
  sandbox: Sandbox,
  process: Process,
  controller: Controller,
) -> Session {
  let #(client, server) = websocket.pair()
  websocket.binary_array_buffer(server)
  websocket.accept(server)
  ref.update(sandbox.sessions, fn(n) { n + 1 })
  let exited = ref.new(False)
  let open = ref.new(True)
  container.on_exit(process, fn() { ref.set(exited, True) })
  let close = fn() {
    case ref.get(open) {
      False -> Nil
      True -> {
        ref.set(open, False)
        ref.update(sandbox.sessions, fn(n) { n - 1 })
        case ref.get(exited) {
          True -> Nil
          False -> abort.abort(controller)
        }
        durable_object.wait_until(sandbox.state, activity.touch(sandbox))
      }
    }
  }
  websocket.on_close(server, close)
  websocket.on_error(server, close)
  Session(client, server, close)
}

/// Writes to the process without waiting; failures are ignored.
pub fn write(writer: Writer, bytes: stream.Bytes) -> Nil {
  let _ = js.attempt(stream.write(writer, bytes))
  Nil
}

/// Closes the process's input without waiting; failures are ignored.
pub fn end(writer: Writer) -> Nil {
  let _ = js.attempt(stream.close(writer))
  Nil
}

/// Keeps the object alive while `work` runs.
pub fn background(sandbox: Sandbox, work: promise.Promise(a)) -> Nil {
  durable_object.wait_until(sandbox.state, work)
}
