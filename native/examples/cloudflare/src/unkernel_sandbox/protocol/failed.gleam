//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// A guest operation that could not start: the error, then exit status 127,
//// as Herdr (stderr frame) or Rex (text) report it to the gateway.

import cloudflare/stream
import cloudflare/websocket
import cloudflare/worker.{type Response}
import gleam/option.{None}
import unkernel_sandbox/protocol/frames

pub type Kind {
  Rex
  Herdr
}

pub fn response(message: String, kind: Kind) -> Response {
  let #(client, server) = websocket.pair()
  websocket.accept(server)
  case kind {
    Herdr ->
      websocket.send_bytes(
        server,
        stream.from_bit_array(frames.herdr_failure(message)),
      )
    Rex -> websocket.send_text(server, frames.rex_failure(message))
  }
  websocket.send_text(server, frames.exit_message(127))
  websocket.close(server, 1000, None)
  worker.websocket_response(client)
}
