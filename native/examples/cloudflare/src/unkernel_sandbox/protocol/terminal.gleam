//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// An interactive login shell as the user on a pseudo-terminal. Input and
//// output are binary messages; a text message `{ "cols", "rows" }` resizes.

import cloudflare/abort
import cloudflare/container.{ExecOptions}
import cloudflare/js
import cloudflare/stream
import cloudflare/websocket.{Binary, Text}
import cloudflare/worker.{type Response, type Url}
import gleam/dynamic/decode
import gleam/javascript/promise.{type Promise}
import gleam/json
import gleam/option.{Some}
import unkernel_sandbox/config
import unkernel_sandbox/protocol/frames
import unkernel_sandbox/protocol/session
import unkernel_sandbox/sandbox/state.{type Sandbox}

pub fn serve(sandbox: Sandbox, url: Url) -> Promise(Response) {
  let size = fn(name, fallback) {
    frames.clamp_size(js.number_or(worker.url_param(url, name), fallback))
  }
  let controller = abort.controller()
  let options =
    ExecOptions(
      ..container.exec_options(),
      pty: Some(#(size("cols", 80.0), size("rows", 24.0))),
      env: Some(config.user_env()),
      user: Some("user"),
      cwd: Some("/home/user"),
      signal: Some(abort.signal(controller)),
    )
  use shell <- promise.await(container.exec(
    sandbox.container,
    ["/bin/bash", "-l"],
    options,
  ))
  let opened = session.open(sandbox, shell, controller)
  let assert Some(stdin) = container.stdin(shell)
  let assert Some(stdout) = container.stdout(shell)
  let input = stream.writer(stdin)
  let resize = {
    use cols <- decode.field("cols", decode.int)
    use rows <- decode.field("rows", decode.int)
    decode.success(#(cols, rows))
  }
  websocket.on_message(opened.server, fn(message) {
    case message {
      Binary(bytes) -> session.write(input, bytes)
      Text(text) ->
        case json.parse(text, resize) {
          Ok(#(cols, rows)) -> {
            let _ =
              container.resize(
                shell,
                frames.resize_size(cols, 80.0),
                frames.resize_size(rows, 24.0),
              )
            Nil
          }
          Error(_) -> Nil
        }
    }
  })
  session.background(sandbox, {
    let relay =
      stream.for_each(stdout, fn(chunk) {
        websocket.send_bytes(opened.server, chunk)
        True
      })
    use relayed <- promise.map(js.attempt(relay))
    case relayed {
      Ok(_) -> websocket.close(opened.server, 1000, Some("shell exited"))
      Error(_) ->
        websocket.close(opened.server, 1011, Some("terminal output failed"))
    }
    opened.close()
  })
  promise.resolve(worker.websocket_response(opened.client))
}
