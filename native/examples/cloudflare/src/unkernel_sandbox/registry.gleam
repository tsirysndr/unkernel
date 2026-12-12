//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The Registry Durable Object: the machine API the gateway calls. It holds
//// the worker identity, admits owners against the slots and routes each
//// owner to its Sandbox Durable Object.

import cloudflare/durable_object.{type SqlStorage, type Stub}
import cloudflare/js
import cloudflare/worker.{type Env, type Request, type Response}
import gleam/dynamic.{type Dynamic}
import gleam/dynamic/decode
import gleam/float
import gleam/int
import gleam/javascript/promise.{type Promise}
import gleam/json
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string
import unkernel_sandbox/config
import unkernel_sandbox/http
import unkernel_sandbox/registry/machines.{type Machine, Machine}
import unkernel_sandbox/routes

pub type Registry {
  Registry(env: Env, sql: SqlStorage, slots: Float, instance: String)
}

pub fn new(state: durable_object.State, env: Env) -> Registry {
  let sql = durable_object.sql(durable_object.storage(state))
  let instance = option.unwrap(worker.env_string(env, "INSTANCE"), "")
  machines.setup(sql, instance)
  Registry(env, sql, js.number(worker.env_string(env, "SLOTS")), instance)
}

fn sandbox(registry: Registry, id: String) -> Stub {
  durable_object.get_by_name(
    durable_object.namespace(registry.env, "SANDBOX"),
    id,
  )
}

pub fn fetch(registry: Registry, request: Request) -> Promise(Response) {
  let url = worker.parse_url(worker.request_url(request))
  let path = worker.url_pathname(url)
  let method = worker.request_method(request)
  let node = machines.node(registry.sql)
  let assert Ok(#(mib, disk)) = config.sizes(registry.instance)
  let usage = routes.ssh_machine(path)
  case worker.request_header(request, "x-unkernel-node") {
    Some(expected) if expected != "" && expected != node ->
      promise.resolve(http.failure(409, "worker identity changed"))
    _ ->
      case method, path, usage {
        "GET", "/v1/ssh-node", _ -> {
          let keys = json.array(machines.owners(registry.sql), json.string)
          json.object([
            #("id", json.string(node)),
            #("keys", keys),
            #("relocation", json.int(0)),
          ])
          |> ok
        }
        "GET", "/v1/ssh-node/resources", _ -> {
          let free =
            float.max(
              0.0,
              registry.slots -. int.to_float(machines.used(registry.sql)),
            )
          json.object([
            #("cpus", json.float(free)),
            #("cpu_overcommit", json.bool(False)),
            #(
              "memory_bytes",
              json.float(free *. int.to_float(mib) *. 1_048_576.0),
            ),
            #(
              "disk_bytes",
              json.float(free *. int.to_float(disk) *. 1_000_000.0),
            ),
          ])
          |> ok
        }
        "POST", "/v1/ssh-node", _ -> admit(registry, request, node, None)
        // The dashboard's guest monitor stream for an instance.
        "GET", "/v1/events", _ ->
          case
            worker.url_param(url, "monitor")
            |> option.then(machines.by_instance(registry.sql, _))
          {
            Some(machine) ->
              durable_object.stub_fetch(sandbox(registry, machine.id), request)
            None -> promise.resolve(http.failure(404, "unknown instance"))
          }
        "PUT", _, Some(owner) -> admit(registry, request, node, Some(owner))
        "GET", _, Some(owner) -> describe(registry, owner, mib)
        _, _, _ ->
          case routes.machine(path) {
            None ->
              promise.resolve(http.failure(404, "unknown worker endpoint"))
            Some(#(instance, op)) ->
              operate(registry, request, method, instance, op)
          }
      }
  }
}

fn ok(body: json.Json) -> Promise(Response) {
  promise.resolve(worker.json_response(body, 200))
}

fn claimed(result: Dynamic, success: json.Json) -> Response {
  let refusal = {
    use error <- decode.field("error", decode.string)
    use status <- decode.field("status", decode.int)
    decode.success(#(status, error))
  }
  case decode.run(result, refusal) {
    Ok(#(status, error)) if error != "" -> http.failure(status, error)
    _ -> worker.json_response(success, 200)
  }
}

/// Admits an owner (`POST /v1/ssh-node` checks only) and claims its sandbox.
fn admit(
  registry: Registry,
  request: Request,
  node: String,
  owner: Option(String),
) -> Promise(Response) {
  use spec <- promise.await(worker.request_json(request))
  let guest = field(spec, "guest", decode.string)
  let image = option.then(guest, config.image_for(registry.instance, _))
  let daily = field(spec, "daily_seconds", decode.int)
  let existing = option.then(owner, machines.by_owner(registry.sql, _))
  let instance = option.then(existing, fn(m: Machine) { m.instance })
  let full = int.to_float(machines.used(registry.sql)) >=. registry.slots
  case guest, image {
    Some(guest), Some(image) -> {
      let available =
        config.available(worker.env_string(registry.env, "IMAGES"))
      let daily =
        option.then(daily, fn(d) {
          case d >= 1 && d <= 86_400 {
            True -> Some(d)
            False -> None
          }
        })
      case list.contains(available, image), daily, instance, owner, existing {
        False, _, _, _, _ ->
          promise.resolve(http.failure(503, guest <> " is not available yet"))
        True, None, _, _, _ ->
          promise.resolve(http.failure(422, "invalid daily running time"))
        True, _, None, _, _ if full ->
          promise.resolve(http.failure(429, "worker capacity reached"))
        True, _, _, None, _ -> ok(json.string(node))
        True, _, _, Some(_), Some(m) if m.guest != guest ->
          promise.resolve(http.failure(409, "guest profile changed"))
        True, Some(daily), _, Some(owner), _ ->
          claim(registry, owner, guest, image, daily, existing)
      }
    }
    _, _ -> {
      let hosted = list.map(config.profiles(registry.instance), fn(p) { p.0 })
      promise.resolve(http.failure(
        422,
        "this worker hosts " <> string.join(hosted, ", "),
      ))
    }
  }
}

fn field(
  spec: Result(Dynamic, Nil),
  name: String,
  decoder: decode.Decoder(a),
) -> Option(a) {
  case spec {
    Ok(spec) ->
      decode.run(spec, decode.at([name], decoder)) |> option.from_result
    Error(_) -> None
  }
}

fn claim(
  registry: Registry,
  owner: String,
  guest: String,
  image: String,
  daily: Int,
  existing: Option(Machine),
) -> Promise(Response) {
  let id =
    option.map(existing, fn(m: Machine) { m.id })
    |> option.lazy_unwrap(machines.random_id)
  let instance = case option.then(existing, fn(m: Machine) { m.instance }) {
    Some(instance) -> instance
    None -> {
      let instance = machines.random_id() <> machines.random_id()
      machines.insert(registry.sql, Machine(owner, id, Some(instance), guest))
      instance
    }
  }
  let identity =
    js.object([
      #("owner", dynamic.string(owner)),
      #("instance", dynamic.string(instance)),
    ])
  use result <- promise.map(
    durable_object.call(sandbox(registry, id), "claim", [
      dynamic.int(daily),
      dynamic.string(image),
      identity,
    ]),
  )
  claimed(result, json.object([#("id", json.string(instance))]))
}

/// The owner's sandbox, `{ id: null, state: null }` after a delete.
fn describe(registry: Registry, owner: String, mib: Int) -> Promise(Response) {
  case machines.by_owner(registry.sql, owner) {
    None -> promise.resolve(http.failure(404, "unknown owner"))
    Some(Machine(instance: None, ..)) ->
      ok(json.object([#("id", json.null()), #("state", json.null())]))
    Some(Machine(instance: Some(instance), id:, guest:, ..)) -> {
      let head =
        json.object([
          #("id", json.string(instance)),
          #("parent_id", json.null()),
          #("name", json.string(guest <> "-" <> string.slice(id, 0, 16))),
          #("cpus", json.int(1)),
          #("memory_mib", json.int(mib)),
        ])
      use status <- promise.map(
        durable_object.call(sandbox(registry, id), "status", []),
      )
      worker.value_response(js.merge(js.from_json(head), status), 200)
    }
  }
}

/// `/v1/machines/INSTANCE[/OPERATION]`.
fn operate(
  registry: Registry,
  request: Request,
  method: String,
  instance: String,
  op: Option(String),
) -> Promise(Response) {
  case machines.by_instance(registry.sql, instance) {
    None -> promise.resolve(http.failure(404, "unknown instance"))
    Some(machine) -> {
      let box = sandbox(registry, machine.id)
      let stop = fn(purge) {
        durable_object.call(box, "stop", [dynamic.bool(purge)])
      }
      case method, op {
        "DELETE", None | "DELETE", Some("purge") -> {
          let purge = op == Some("purge")
          use _ <- promise.map(stop(purge))
          // Deleting keeps /home for the owner's next login; purge drops it.
          case purge {
            True -> machines.delete(registry.sql, instance)
            False -> machines.release(registry.sql, instance)
          }
          http.empty(204)
        }
        "POST", Some("stop") ->
          promise.map(stop(False), fn(_) { http.empty(204) })
        "POST", Some("start") | "POST", Some("restart") -> {
          use _ <- promise.await(case op == Some("restart") {
            True -> stop(False)
            False -> promise.resolve(dynamic.nil())
          })
          use result <- promise.map(durable_object.call(box, "claim", []))
          claimed(result, json.object([#("started", json.bool(True))]))
        }
        "GET", None -> {
          use status <- promise.map(
            durable_object.call(box, "status", [dynamic.bool(True)]),
          )
          let head =
            js.from_json(json.object([#("registry", json.string(config.code))]))
          worker.value_response(js.merge(head, status), 200)
        }
        "GET", Some(_) -> durable_object.stub_fetch(box, request)
        _, _ -> promise.resolve(http.failure(404, "unknown worker endpoint"))
      }
    }
  }
}
