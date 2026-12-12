//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// A guest port: connect first, then mark the stream with RS so that the
//// gateway hears "ready" only for a live connection; "eof" ends either
//// direction.

import cloudflare/abort
import cloudflare/container.{ExecOptions, StderrIgnore, StdinPipe}
import cloudflare/js
import cloudflare/stream
import cloudflare/websocket.{Binary, Text}
import cloudflare/worker.{type Response}
import gleam/bit_array
import gleam/int
import gleam/javascript/promise.{type Promise}
import gleam/option.{None, Some}
import unkernel_sandbox/protocol/frames
import unkernel_sandbox/protocol/session
import unkernel_sandbox/ref
import unkernel_sandbox/sandbox/state.{type Sandbox}

/// Connect first, then mark the stream with RS. Only the Debian image has
/// socat; the others relay with two cat processes (a background job's stdin
/// is /dev/null, so the writer reads a copy of the real one) and end when
/// the guest closes the connection, as socat does.
const script =
  "exec 3<>/dev/tcp/127.0.0.1/\"$1\" || exit 1; printf \"\\036\"; command -v socat >/dev/null && exec socat - FD:3; exec 4<&0; cat <&3 & r=$!; cat <&4 >&3 & w=$!; wait $r; kill $w 2>/dev/null"

pub fn serve(sandbox: Sandbox, port: Int) -> Promise(Response) {
  let controller = abort.controller()
  let options =
    ExecOptions(
      ..container.exec_options(),
      stdin: Some(StdinPipe),
      stderr: Some(StderrIgnore),
      user: Some("user"),
      signal: Some(abort.signal(controller)),
    )
  let command = ["bash", "-c", script, "forward", int.to_string(port)]
  use relay <- promise.await(container.exec(sandbox.container, command, options))
  let opened = session.open(sandbox, relay, controller)
  let assert Some(stdin) = container.stdin(relay)
  let assert Some(stdout) = container.stdout(relay)
  let input = stream.writer(stdin)
  websocket.on_message(opened.server, fn(message) {
    case message {
      Binary(bytes) -> session.write(input, bytes)
      Text("eof") -> session.end(input)
      Text(_) -> Nil
    }
  })
  let ready = ref.new(False)
  let send = fn(bits) {
    case bit_array.byte_size(bits) {
      0 -> Nil
      _ -> websocket.send_bytes(opened.server, stream.from_bit_array(bits))
    }
  }
  session.background(sandbox, {
    let copied =
      stream.for_each(stdout, fn(chunk) {
        let bits = stream.to_bit_array(chunk)
        case ref.get(ready) {
          True -> {
            send(bits)
            True
          }
          False ->
            case frames.strip_marker(bits) {
              Error(_) -> False
              Ok(rest) -> {
                ref.set(ready, True)
                websocket.send_text(opened.server, "ready")
                send(rest)
                True
              }
            }
        }
      })
    use result <- promise.map(js.attempt(copied))
    case result {
      Ok(_) -> {
        case ref.get(ready) {
          True -> websocket.send_text(opened.server, "eof")
          False ->
            websocket.send_text(
              opened.server,
              "connection to port " <> int.to_string(port) <> " refused",
            )
        }
        websocket.close(opened.server, 1000, None)
      }
      Error(_) ->
        websocket.close(opened.server, 1011, Some("guest connection failed"))
    }
    opened.close()
  })
  promise.resolve(worker.websocket_response(opened.client))
}
