//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Requests the Registry forwards to a Sandbox: the boot log and the guest
//// WebSockets (terminal, Rex, Herdr, TCP forwards).

import cloudflare/container
import cloudflare/durable_object
import cloudflare/js
import cloudflare/timer
import cloudflare/websocket
import cloudflare/worker.{type Request, type Response, type Url}
import gleam/int
import gleam/javascript/promise.{type Promise}
import gleam/option.{None, Some}
import gleam/string
import unkernel_sandbox/http
import unkernel_sandbox/lease
import unkernel_sandbox/protocol/forward
import unkernel_sandbox/protocol/herdr
import unkernel_sandbox/protocol/rex
import unkernel_sandbox/protocol/terminal
import unkernel_sandbox/ref
import unkernel_sandbox/routes
import unkernel_sandbox/sandbox/activity
import unkernel_sandbox/sandbox/monitor
import unkernel_sandbox/sandbox/start
import unkernel_sandbox/sandbox/state.{type Sandbox}

pub fn handle(sandbox: Sandbox, request: Request) -> Promise(Response) {
  let url = worker.parse_url(worker.request_url(request))
  let path = worker.url_pathname(url)
  let upgrade =
    worker.request_header(request, "Upgrade") |> option.map(string.lowercase)
  case path == "/v1/events", string.ends_with(path, "/logs"), upgrade {
    True, _, _ ->
      promise.resolve(case container.running(sandbox.container) {
        True -> monitor.serve(sandbox)
        False -> http.empty(503)
      })
    _, True, _ -> logs(sandbox, url)
    _, False, Some("websocket") -> guest(sandbox, url, path)
    _, False, _ -> promise.resolve(http.empty(426))
  }
}

/// The boot log from an offset of the current run; `all` from the start,
/// `follow` waits half a second for more.
fn logs(sandbox: Sandbox, url: Url) -> Promise(Response) {
  let length = js.length(ref.get(sandbox.log))
  let same_run =
    worker.url_param(url, "run") == Some(int.to_string(ref.get(sandbox.run)))
  let offset = case worker.url_has_param(url, "all") {
    True -> 0
    False ->
      case same_run, js.safe_integer(worker.url_param(url, "offset")) {
        True, Ok(offset) if offset <= length -> offset
        _, _ -> length
      }
  }
  use _ <- promise.await(
    case worker.url_has_param(url, "follow") && offset == length {
      True -> timer.sleep(500)
      False -> promise.resolve(Nil)
    },
  )
  let headers = [
    #("x-log-run", int.to_string(ref.get(sandbox.run))),
    #("x-log-offset", int.to_string(offset)),
  ]
  promise.resolve(worker.text_response(
    Some(js.slice_from(ref.get(sandbox.log), offset)),
    200,
    headers,
  ))
}

fn guest(sandbox: Sandbox, url: Url, path: String) -> Promise(Response) {
  let rex_op = routes.rex_op(path)
  let is_herdr = string.ends_with(path, "/herdr")
  let port = case routes.tcp_port(path) {
    Some(digits) -> Some(routes.valid_port(digits))
    None -> None
  }
  case port {
    Some(Error(_)) -> promise.resolve(http.text(400, "invalid port"))
    _ -> {
      use woken <- promise.await(wake(sandbox))
      case woken, is_herdr {
        False, _ -> promise.resolve(http.text(503, "container stopped"))
        // The gateway's Herdr bridge retries a 409 until the container is ready.
        True, True -> {
          use ready <- promise.await(start.ready_within(sandbox, 10_000))
          case ready {
            True -> herdr.serve(sandbox, url)
            False -> promise.resolve(http.text(409, "container starting"))
          }
        }
        True, False -> {
          use ready <- promise.await(start.ready_within(sandbox, 10_000))
          case ready, rex_op, port {
            False, _, _ -> promise.resolve(starting())
            True, Some(op), _ -> rex.serve(sandbox, op)
            True, None, Some(Ok(port)) -> forward.serve(sandbox, port)
            True, None, _ -> terminal.serve(sandbox, url)
          }
        }
      }
    }
  }
}

/// Wakes an idle sandbox within today's allowance; `False` for a stopped one.
fn wake(sandbox: Sandbox) -> Promise(Bool) {
  case container.running(sandbox.container) {
    True -> promise.resolve(True)
    False -> {
      use lease <- promise.await(lease.load(sandbox.storage, None, False))
      use idle <- promise.await(durable_object.get(sandbox.storage, "idle"))
      let idle = case idle {
        Some(idle) -> js.truthy(idle)
        None -> False
      }
      case idle && lease.deadline > js.now() {
        False -> promise.resolve(False)
        True -> {
          use _ <- promise.await(
            js.attempt(state.exclusive(sandbox, fn() { start.launch(sandbox) })),
          )
          use _ <- promise.await(activity.touch(sandbox))
          promise.resolve(True)
        }
      }
    }
  }
}

/// A close without output makes the gateway check the state and retry.
fn starting() -> Response {
  let #(client, server) = websocket.pair()
  websocket.accept(server)
  websocket.close(server, 1013, Some("container starting"))
  worker.websocket_response(client)
}
