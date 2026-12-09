// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import gleam/bit_array
import gleam/dynamic/decode
import gleam/json
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/result

pub type Client

pub type Pty

pub type Error {
  Http(Int)
  Transport(String)
}

pub type PtyFrame {
  Output(BitArray)
  Control(String)
  Closed(Int, String)
}

pub type Sandbox {
  Sandbox(client: Client, key: String)
}

pub type SandboxInfo {
  SandboxInfo(
    key: String,
    instance: Option(String),
    name: Option(String),
    os: String,
    state: String,
  )
}

pub type ExecResult {
  ExecResult(
    stdout: String,
    stderr: String,
    exit_code: Option(Int),
    signal: Option(Int),
  )
}

pub type ExecOptions {
  ExecOptions(
    cwd: Option(String),
    env: List(#(String, String)),
    stdin: Option(String),
    timeout_ms: Int,
  )
}

pub fn client(api_key: String) -> Client {
  with_base_url(api_key, "https://ssh.tsiry-sandratraina.com")
}

@external(erlang, "unkernel_sdk_core", "client")
pub fn with_base_url(api_key: String, base_url: String) -> Client

@external(erlang, "unkernel_sdk_core", "request")
fn request(
  client: Client,
  method: String,
  suffix: String,
  body: String,
) -> Result(String, Error)

@external(erlang, "unkernel_sdk_core", "segment")
fn segment(value: String) -> String

fn metadata() -> decode.Decoder(SandboxInfo) {
  use key <- decode.field("key", decode.string)
  use instance <- decode.field("instance", decode.optional(decode.string))
  use name <- decode.field("name", decode.optional(decode.string))
  use os <- decode.field("os", decode.string)
  use state <- decode.field("state", decode.string)
  decode.success(SandboxInfo(key:, instance:, name:, os:, state:))
}

fn parse(
  response: Result(String, Error),
  decoder: decode.Decoder(a),
) -> Result(a, Error) {
  use body <- result.try(response)
  json.parse(body, decoder)
  |> result.map_error(fn(_) { Transport("Invalid gateway response") })
}

pub fn list(client: Client) -> Result(List(SandboxInfo), Error) {
  request(client, "GET", "", "") |> parse(decode.list(metadata()))
}

pub fn create(
  client: Client,
  name: String,
  os: Option(String),
) -> Result(Sandbox, Error) {
  let body =
    json.object([
      #("name", json.string(name)),
      #("os", json.nullable(os, json.string)),
    ])
  request(client, "POST", "", json.to_string(body))
  |> parse(metadata())
  |> result.map(fn(info) { Sandbox(client, info.key) })
}

pub fn get(client: Client, name: String) -> Result(Sandbox, Error) {
  request(client, "GET", "/by-name/" <> segment(name), "")
  |> parse(metadata())
  |> result.map(fn(info) { Sandbox(client, info.key) })
}

fn call(
  sandbox: Sandbox,
  method: String,
  suffix: String,
  body: String,
) -> Result(String, Error) {
  request(sandbox.client, method, "/" <> segment(sandbox.key) <> suffix, body)
}

pub fn info(sandbox: Sandbox) -> Result(SandboxInfo, Error) {
  call(sandbox, "GET", "", "") |> parse(metadata())
}

pub fn start(sandbox: Sandbox) -> Result(Nil, Error) {
  call(sandbox, "POST", "/start", "") |> result.replace(Nil)
}

pub fn stop(sandbox: Sandbox) -> Result(Nil, Error) {
  call(sandbox, "POST", "/stop", "") |> result.replace(Nil)
}

pub fn restart(sandbox: Sandbox) -> Result(Nil, Error) {
  call(sandbox, "POST", "/restart", "") |> result.replace(Nil)
}

pub fn delete(sandbox: Sandbox) -> Result(Nil, Error) {
  use info <- result.try(info(sandbox))
  case info.instance {
    Some(instance) ->
      call(sandbox, "DELETE", "/instances/" <> segment(instance), "")
      |> result.replace(Nil)
    None -> Error(Http(409))
  }
}

pub fn exec(
  sandbox: Sandbox,
  command: String,
  args: List(String),
) -> Result(ExecResult, Error) {
  exec_with(sandbox, command, args, ExecOptions(None, [], None, 30_000))
}

pub fn exec_with(
  sandbox: Sandbox,
  command: String,
  args: List(String),
  options: ExecOptions,
) -> Result(ExecResult, Error) {
  let body =
    json.object([
      #("command", json.string(command)),
      #("args", json.array(args, json.string)),
      #(
        "env",
        json.object(
          list.map(options.env, fn(pair) { #(pair.0, json.string(pair.1)) }),
        ),
      ),
      #("timeout_ms", json.int(options.timeout_ms)),
      ..optional_field(
        "cwd",
        options.cwd,
        optional_field("stdin", options.stdin, []),
      )
    ])
  let decoder = {
    use stdout <- decode.field("stdout", decode.string)
    use stderr <- decode.field("stderr", decode.string)
    use exit_code <- decode.field("exit_code", decode.optional(decode.int))
    use signal <- decode.field("signal", decode.optional(decode.int))
    decode.success(ExecResult(stdout:, stderr:, exit_code:, signal:))
  }
  call(sandbox, "POST", "/exec", json.to_string(body)) |> parse(decoder)
}

fn optional_field(
  key: String,
  value: Option(String),
  rest: List(#(String, json.Json)),
) -> List(#(String, json.Json)) {
  case value {
    None -> rest
    Some(value) -> [#(key, json.string(value)), ..rest]
  }
}

pub fn read_file(sandbox: Sandbox, path: String) -> Result(BitArray, Error) {
  let decoder = {
    use data <- decode.field("data", decode.string)
    decode.success(data)
  }
  use data <- result.try(
    call(sandbox, "GET", "/files?path=" <> segment(path), "") |> parse(decoder),
  )
  bit_array.base64_decode(data)
  |> result.map_error(fn(_) { Transport("Invalid file data") })
}

pub fn write_file(
  sandbox: Sandbox,
  path: String,
  data: BitArray,
) -> Result(Nil, Error) {
  let body =
    json.object([#("data", json.string(bit_array.base64_encode(data, True)))])
  call(sandbox, "PUT", "/files?path=" <> segment(path), json.to_string(body))
  |> result.replace(Nil)
}

pub fn pty(sandbox: Sandbox, cols: Int, rows: Int) -> Result(Pty, Error) {
  open_pty(sandbox.client, sandbox.key, cols, rows)
}

@external(erlang, "unkernel_sdk_core", "open_pty")
fn open_pty(
  client: Client,
  key: String,
  cols: Int,
  rows: Int,
) -> Result(Pty, Error)

@external(erlang, "unkernel_sdk_core", "pty_send")
pub fn pty_send(pty: Pty, bytes: BitArray) -> Nil

@external(erlang, "unkernel_sdk_core", "pty_resize")
pub fn pty_resize(pty: Pty, cols: Int, rows: Int) -> Nil

@external(erlang, "unkernel_sdk_core", "pty_receive")
pub fn pty_receive(pty: Pty, timeout_ms: Int) -> Result(PtyFrame, Error)

@external(erlang, "unkernel_sdk_core", "pty_close")
pub fn pty_close(pty: Pty) -> Nil
