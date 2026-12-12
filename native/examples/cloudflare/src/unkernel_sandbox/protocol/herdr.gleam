//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// herdr-core for the gateway's Herdr bridge (herdr.rs): stdout and stderr
//// frames tagged 0 and 1, then "exit:N". Input is binary, then "eof".

import cloudflare/abort
import cloudflare/container.{ExecOptions, StdinPipe}
import cloudflare/js
import cloudflare/stream.{type ReadableStream}
import cloudflare/websocket.{type WebSocket, Binary, Text}
import cloudflare/worker.{type Response, type Url}
import gleam/javascript/promise.{type Promise}
import gleam/option.{None, Some}
import unkernel_sandbox/config
import unkernel_sandbox/http
import unkernel_sandbox/protocol/failed
import unkernel_sandbox/protocol/frames
import unkernel_sandbox/protocol/session
import unkernel_sandbox/ref
import unkernel_sandbox/routes
import unkernel_sandbox/sandbox/state.{type Sandbox}

pub fn serve(sandbox: Sandbox, url: Url) -> Promise(Response) {
  let op = worker.url_param(url, "op")
  let name = worker.url_param(url, "session")
  let valid = case name {
    Some(name) -> op == Some("connect") && routes.valid_session(name)
    None -> True
  }
  case valid, frames.herdr_command(op, name) {
    True, Some(command) -> run(sandbox, command)
    _, _ -> promise.resolve(http.empty(400))
  }
}

fn run(sandbox: Sandbox, command: List(String)) -> Promise(Response) {
  let controller = abort.controller()
  let options =
    ExecOptions(
      ..container.exec_options(),
      stdin: Some(StdinPipe),
      env: Some(config.user_env()),
      user: Some("user"),
      cwd: Some("/home/user"),
      signal: Some(abort.signal(controller)),
    )
  use started <- promise.await(
    js.attempt(container.exec(sandbox.container, command, options)),
  )
  case started {
    Error(message) ->
      promise.resolve(failed.response(
        "herdr-core is unavailable in this sandbox: " <> message,
        failed.Herdr,
      ))
    Ok(child) -> {
      let opened = session.open(sandbox, child, controller)
      let assert Some(stdin) = container.stdin(child)
      let assert Some(stdout) = container.stdout(child)
      let assert Some(stderr) = container.stderr(child)
      let input = stream.writer(stdin)
      let eof = ref.new(False)
      websocket.on_message(opened.server, fn(message) {
        case ref.get(eof), message {
          True, _ ->
            websocket.close(opened.server, 1008, Some("invalid Herdr input"))
          False, Text("eof") -> {
            ref.set(eof, True)
            session.end(input)
          }
          False, Text(_) ->
            websocket.close(opened.server, 1008, Some("invalid Herdr input"))
          False, Binary(bytes) -> session.write(input, bytes)
        }
      })
      session.background(sandbox, {
        let relay = {
          use _ <- promise.await(
            promise.await_list([
              frame(opened.server, stdout, 0),
              frame(opened.server, stderr, 1),
            ]),
          )
          use code <- promise.map(container.exit_code(child))
          websocket.send_text(opened.server, frames.exit_message(code))
          websocket.close(opened.server, 1000, None)
        }
        use relayed <- promise.map(js.attempt(relay))
        case relayed {
          Ok(_) -> Nil
          Error(_) ->
            websocket.close(
              opened.server,
              1011,
              Some("Herdr guest process unavailable"),
            )
        }
        opened.close()
      })
      promise.resolve(worker.websocket_response(opened.client))
    }
  }
}

fn frame(server: WebSocket, output: ReadableStream, tag: Int) -> Promise(Nil) {
  use chunk <- stream.for_each(output)
  let framed = frames.herdr_frame(tag, stream.to_bit_array(chunk))
  websocket.send_bytes(server, stream.from_bit_array(framed))
  True
}
