//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The functions src/worker.mjs calls: the Worker's fetch handler and the
//// methods of the Registry and Sandbox Durable Objects, with their RPC
//// arguments decoded.

import cloudflare/durable_object.{type State}
import cloudflare/js
import cloudflare/worker.{type Env, type Request, type Response}
import gleam/dynamic.{type Dynamic}
import gleam/dynamic/decode
import gleam/javascript/promise.{type Promise}
import gleam/option.{type Option, None, Some}
import unkernel_sandbox/config
import unkernel_sandbox/http
import unkernel_sandbox/registry.{type Registry}
import unkernel_sandbox/sandbox/lifecycle
import unkernel_sandbox/sandbox/requests
import unkernel_sandbox/sandbox/state.{type Sandbox}
import unkernel_sandbox/sandbox/status

/// Authenticates the gateway and hands the request to the Registry. Plain
/// responses carry the code version.
pub fn worker_fetch(request: Request, env: Env) -> Promise(Response) {
  let authorized = case worker.env_string(env, "TOKEN") {
    Some(token) ->
      worker.request_header(request, "Authorization")
      == Some("Bearer " <> token)
    None -> False
  }
  case authorized {
    False ->
      promise.resolve(http.failure(401, "worker authentication required"))
    True -> {
      let registry =
        durable_object.get_by_name(
          durable_object.namespace(env, "REGISTRY"),
          "node",
        )
      use response <- promise.map(durable_object.stub_fetch(registry, request))
      case worker.has_websocket(response) {
        True -> response
        False -> worker.with_header(response, "x-unkernel-worker", config.code)
      }
    }
  }
}

pub fn registry_new(ctx: State, env: Env) -> Registry {
  registry.new(ctx, env)
}

pub fn registry_fetch(object: Registry, request: Request) -> Promise(Response) {
  registry.fetch(object, request)
}

/// `monitor` is the text of native/crates/api/src/monitor.sh.
pub fn sandbox_new(ctx: State, env: Env, monitor: String) -> Sandbox {
  state.new(ctx, env, monitor)
}

/// Re-arms the container's inactivity timeout for this new instance.
pub fn sandbox_resume(sandbox: Sandbox) -> Promise(Nil) {
  lifecycle.resume(sandbox)
}

fn optional(value: Dynamic, decoder: decode.Decoder(a)) -> Option(a) {
  case js.truthy(value) {
    False -> None
    True -> decode.run(value, decoder) |> option.from_result
  }
}

/// `claim(seconds, image, identity)`, each optional.
pub fn sandbox_claim(
  sandbox: Sandbox,
  seconds: Dynamic,
  image: Dynamic,
  identity: Dynamic,
) -> Promise(Dynamic) {
  let seconds = decode.run(seconds, decode.int) |> option.from_result
  let image = optional(image, decode.string)
  let identity = case js.truthy(identity) {
    True -> Some(identity)
    False -> None
  }
  lifecycle.claim(sandbox, seconds, image, identity)
}

/// `status(detail)`.
pub fn sandbox_status(sandbox: Sandbox, detail: Dynamic) -> Promise(Dynamic) {
  status.status(sandbox, js.truthy(detail))
}

/// `stop(purge, idle)`.
pub fn sandbox_stop(
  sandbox: Sandbox,
  purge: Dynamic,
  idle: Dynamic,
) -> Promise(Nil) {
  lifecycle.stop(sandbox, js.truthy(purge), js.truthy(idle))
}

pub fn sandbox_fetch(sandbox: Sandbox, request: Request) -> Promise(Response) {
  requests.handle(sandbox, request)
}

pub fn sandbox_alarm(sandbox: Sandbox) -> Promise(Nil) {
  lifecycle.alarm(sandbox)
}
