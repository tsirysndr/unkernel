//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The sandbox's status for the machine API, with diagnostics on request.

import cloudflare/container
import cloudflare/durable_object
import cloudflare/js
import gleam/dynamic.{type Dynamic}
import gleam/dynamic/decode
import gleam/javascript/promise.{type Promise}
import gleam/json.{type Json}
import gleam/option.{None, Some}
import unkernel_sandbox/config
import unkernel_sandbox/lease
import unkernel_sandbox/ref
import unkernel_sandbox/sandbox/state.{type Sandbox}

fn stored(sandbox: Sandbox, key: String) -> Promise(Bool) {
  use value <- promise.map(durable_object.get(sandbox.storage, key))
  case value {
    Some(value) -> js.truthy(value)
    None -> False
  }
}

/// The state ("running" also for an idle stop within today's allowance),
/// the tailnet address, disk size and remaining seconds; with `detail`, the
/// saved state and the code version too.
pub fn status(sandbox: Sandbox, detail: Bool) -> Promise(Dynamic) {
  use lease <- promise.await(lease.load(sandbox.storage, None, False))
  use idle <- promise.await(case lease.deadline > js.now() {
    True -> stored(sandbox, "idle")
    False -> promise.resolve(False)
  })
  use saved <- promise.await(case detail {
    True -> promise.map(saved(sandbox, idle), Some)
    False -> promise.resolve(None)
  })
  let running = container.running(sandbox.container)
  use tailnet <- promise.await(case running {
    True -> durable_object.get_as(sandbox.storage, "tailnet", tailnet_decoder())
    False -> promise.resolve(None)
  })
  let assert Ok(#(_, disk_mb)) = config.sizes(sandbox.instance)
  let state = case running || idle {
    True -> "running"
    False -> "exited"
  }
  let fields = [
    #("state", json.string(state)),
    #("network", json.nullable(tailnet, fn(t) { t })),
    #("can_share", json.bool(False)),
    #("can_branch", json.bool(False)),
    #("disk_bytes", json.int(disk_mb * 1_000_000)),
    #("remaining_seconds", json.int(lease.remaining_seconds(lease, js.now()))),
  ]
  let fields = case saved {
    Some(saved) -> [
      #("saved", saved),
      #("sandbox", json.string(config.code)),
      ..fields
    ]
    None -> fields
  }
  promise.resolve(js.from_json(json.object(fields)))
}

fn saved(sandbox: Sandbox, idle: Bool) -> Promise(Json) {
  use container <- promise.await(stored(sandbox, "snapshot"))
  use home <- promise.await(stored(sandbox, "home"))
  use live <- promise.await(stored(sandbox, "live"))
  json.object([
    #("container", json.bool(container)),
    #("home", json.bool(home)),
    #("live", json.bool(live)),
    #("idle", json.bool(idle)),
    #("ready", json.bool(ref.get(sandbox.ready))),
    #("starting", json.bool(option.is_some(ref.get(sandbox.readying)))),
  ])
  |> promise.resolve
}

fn tailnet_decoder() -> decode.Decoder(Json) {
  use hostname <- decode.field("hostname", decode.string)
  use ip <- decode.field("ip", decode.string)
  decode.success(
    json.object([#("hostname", json.string(hostname)), #("ip", json.string(ip))]),
  )
}
