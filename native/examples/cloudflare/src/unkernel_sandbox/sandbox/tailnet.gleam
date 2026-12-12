//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Joins the owner's sandbox tailnet (Headscale) through the gateway host's
//// enrollment endpoint, which checks this owner and instance with the
//// Worker's API token. tailscaled keeps its node identity in /home, which
//// the backup carries across restarts and image updates.

import cloudflare/container.{ExecOptions, StderrCombined, StdoutPipe}
import cloudflare/durable_object
import cloudflare/js
import cloudflare/stream
import cloudflare/timer
import cloudflare/worker
import gleam/dynamic
import gleam/dynamic/decode
import gleam/int
import gleam/javascript/promise.{type Promise}
import gleam/list
import gleam/option.{Some}
import gleam/string
import unkernel_sandbox/ref
import unkernel_sandbox/sandbox/state.{type Sandbox}

const socket = "--socket=/run/tailscale/tailscaled.sock"

const start_daemon =
  "mkdir -p /home/.tailscale /run/tailscale && chmod 700 /home/.tailscale; tun=userspace-networking; [ -c /dev/net/tun ] && tun=tailscale0; setsid tailscaled --state=/home/.tailscale/tailscaled.state --socket=/run/tailscale/tailscaled.sock --tun=$tun </dev/null >/var/log/tailscaled.log 2>&1 &"

type Keys {
  Keys(server: String, auth_key: String, hostname: String)
}

/// Joins the tailnet when the Worker has an enrollment URL and the sandbox
/// knows its owner and instance. Rejects on failure.
pub fn join(sandbox: Sandbox) -> Promise(Nil) {
  let identity_decoder = {
    use owner <- decode.field("owner", decode.string)
    use instance <- decode.field("instance", decode.string)
    decode.success(#(owner, instance))
  }
  use identity <- promise.await(durable_object.get_as(
    sandbox.storage,
    "identity",
    identity_decoder,
  ))
  case worker.env_string(sandbox.env, "ENROLL_URL"), identity {
    Some(url), Some(#(owner, instance)) -> {
      use _ <- promise.await(run(sandbox, ["sh", "-c", start_daemon]))
      use keys <- promise.await(enroll(
        sandbox,
        url <> owner <> "/" <> instance,
        1000,
      ))
      use _ <- promise.await(
        run(sandbox, [
          "tailscale",
          socket,
          "up",
          "--login-server=" <> keys.server,
          "--authkey=" <> keys.auth_key,
          "--hostname=" <> keys.hostname,
          "--accept-dns=false",
          "--timeout=60s",
        ]),
      )
      use ip <- promise.await(run(sandbox, ["tailscale", socket, "ip", "-4"]))
      let ip =
        list.first(string.split(ip, "\n"))
        |> option.from_result
        |> option.unwrap("")
      let tailnet =
        js.object([
          #("hostname", dynamic.string(keys.hostname)),
          #("ip", dynamic.string(ip)),
        ])
      use _ <- promise.await(durable_object.put(
        sandbox.storage,
        "tailnet",
        tailnet,
      ))
      state.note(
        sandbox,
        "unkernel: joined the sandbox network as "
          <> keys.hostname
          <> " ("
          <> ip
          <> ")",
      )
      promise.resolve(Nil)
    }
    _, _ -> promise.resolve(Nil)
  }
}

/// Runs a command; its trimmed output, or a rejection with its tail.
fn run(sandbox: Sandbox, command: List(String)) -> Promise(String) {
  let options =
    ExecOptions(
      ..container.exec_options(),
      stdout: Some(StdoutPipe),
      stderr: Some(StderrCombined),
    )
  use process <- promise.await(container.exec(
    sandbox.container,
    command,
    options,
  ))
  use #(code, output) <- promise.await(container.output(process))
  let text = string.trim(stream.decode_utf8(output))
  case code {
    0 -> promise.resolve(text)
    _ -> {
      let name = list.first(command) |> option.from_result |> option.unwrap("")
      js.reject(name <> ": " <> js.slice_from(text, -300))
    }
  }
}

/// Requests keys until the endpoint answers, backing off up to 30 seconds.
fn enroll(sandbox: Sandbox, url: String, delay: Int) -> Promise(Keys) {
  let token =
    option.unwrap(worker.env_string(sandbox.env, "TOKEN"), "undefined")
  use response <- promise.await(
    worker.fetch(url, "POST", [#("Authorization", "Bearer " <> token)]),
  )
  let status = worker.response_status(response)
  case worker.response_ok(response) {
    True -> {
      use body <- promise.await(worker.response_json(response))
      let decoder = {
        use server <- decode.field("server", decode.string)
        use auth_key <- decode.field("authKey", decode.string)
        use hostname <- decode.field("hostname", decode.string)
        decode.success(Keys(server, auth_key, hostname))
      }
      case decode.run(body, decoder) {
        Ok(keys) -> promise.resolve(keys)
        Error(_) -> js.reject("invalid enrollment reply")
      }
    }
    False ->
      case status == 401 || status == 403 || !ref.get(sandbox.ready) {
        True -> js.reject("enrollment refused: " <> int.to_string(status))
        False -> {
          use _ <- promise.await(timer.sleep(delay))
          enroll(sandbox, url, int.min(30_000, delay * 2))
        }
      }
  }
}
