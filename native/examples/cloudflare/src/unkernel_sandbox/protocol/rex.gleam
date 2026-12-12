//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The user's Rex server, as js/workerd/rex.js runs it: "ready", stdout as
//// binary messages, stderr as "stderr:" text, then "exit:N".

import cloudflare/abort
import cloudflare/container.{ExecOptions, StdinPipe}
import cloudflare/js
import cloudflare/stream
import cloudflare/websocket.{Binary, Text}
import cloudflare/worker.{type Response}
import gleam/javascript/promise.{type Promise}
import gleam/option.{None, Some}
import unkernel_sandbox/config
import unkernel_sandbox/protocol/failed
import unkernel_sandbox/protocol/frames
import unkernel_sandbox/protocol/session
import unkernel_sandbox/sandbox/state.{type Sandbox}

/// `status` runs `autostart-status`, any other operation `dial-stdio`.
pub fn serve(sandbox: Sandbox, op: String) -> Promise(Response) {
  let controller = abort.controller()
  let operation = case op {
    "status" -> "autostart-status"
    _ -> "dial-stdio"
  }
  let options =
    ExecOptions(
      ..container.exec_options(),
      stdin: Some(StdinPipe),
      env: Some(config.user_env()),
      user: Some("user"),
      cwd: Some("/home/user"),
      signal: Some(abort.signal(controller)),
    )
  let command = [
    "/usr/local/bin/rex",
    "--timeout",
    "120s",
    "__internal",
    operation,
  ]
  use started <- promise.await(
    js.attempt(container.exec(sandbox.container, command, options)),
  )
  case started {
    Error(message) ->
      promise.resolve(failed.response(
        "Rex is unavailable in this sandbox: " <> message,
        failed.Rex,
      ))
    Ok(child) -> {
      let opened = session.open(sandbox, child, controller)
      let assert Some(stdin) = container.stdin(child)
      let assert Some(stdout) = container.stdout(child)
      let assert Some(stderr) = container.stderr(child)
      let input = stream.writer(stdin)
      websocket.on_message(opened.server, fn(message) {
        case message {
          Binary(bytes) -> session.write(input, bytes)
          Text("eof") -> session.end(input)
          Text(_) -> Nil
        }
      })
      websocket.send_text(opened.server, "ready")
      session.background(sandbox, {
        let out =
          stream.for_each(stdout, fn(chunk) {
            websocket.send_bytes(opened.server, chunk)
            True
          })
        let err =
          stream.for_each(stderr, fn(chunk) {
            websocket.send_text(
              opened.server,
              "stderr:" <> stream.decode_utf8(chunk),
            )
            True
          })
        let relay = {
          use _ <- promise.await(promise.await_list([out, err]))
          use code <- promise.map(container.exit_code(child))
          websocket.send_text(opened.server, frames.exit_message(code))
        }
        use _ <- promise.map(js.attempt(relay))
        websocket.close(opened.server, 1000, None)
        opened.close()
      })
      promise.resolve(worker.websocket_response(opened.client))
    }
  }
}
