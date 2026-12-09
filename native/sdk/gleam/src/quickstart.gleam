// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
import gleam/bit_array
import gleam/io
import gleam/option.{None, Some}
import unkernel_sdk as sdk

/// Pass the gateway URL on the command line for local development.
pub fn main() {
  let client = case arguments() {
    [url] -> sdk.with_base_url(api_key(), url)
    _ -> sdk.client(api_key())
  }
  let assert Ok(sandbox) = sdk.create(client, "sdk-demo", None)
  let assert Ok(Nil) = sdk.start(sandbox)
  let assert Ok(Nil) =
    sdk.write_file(sandbox, "/tmp/sdk-demo.txt", <<"hello from Gleam\n":utf8>>)
  let assert Ok(sdk.ExecResult(stdout, _, Some(0), _)) =
    sdk.exec_with(
      sandbox,
      "cat",
      ["/tmp/sdk-demo.txt"],
      sdk.ExecOptions(None, [], None, 120_000),
    )
  io.print(stdout)
  let assert Ok(bytes) = sdk.read_file(sandbox, "/tmp/sdk-demo.txt")
  let assert Ok(text) = bit_array.to_string(bytes)
  io.print(text)

  let assert Ok(terminal) = sdk.pty(sandbox, 80, 24)
  let assert Ok(sdk.Control("{\"type\":\"ready\"}")) =
    sdk.pty_receive(terminal, 125_000)
  sdk.pty_resize(terminal, 100, 30)
  sdk.pty_send(terminal, <<"stty size; exit\r":utf8>>)
  raw_stdout()
  drain(terminal)
  sdk.pty_close(terminal)
  let assert Ok(Nil) = sdk.stop(sandbox)
}

fn drain(terminal: sdk.Pty) {
  case sdk.pty_receive(terminal, 10_000) {
    Ok(sdk.Output(bytes)) -> {
      write_bytes(bytes)
      drain(terminal)
    }
    Ok(sdk.Control(_)) -> drain(terminal)
    Ok(sdk.Closed(1000, _)) -> Nil
    _ -> panic as "The PTY disconnected"
  }
}

@external(erlang, "unkernel_sdk_example", "api_key")
fn api_key() -> String

@external(erlang, "unkernel_sdk_example", "arguments")
fn arguments() -> List(String)

@external(erlang, "unkernel_sdk_example", "raw_stdout")
fn raw_stdout() -> Nil

@external(erlang, "unkernel_sdk_example", "write_bytes")
fn write_bytes(bytes: BitArray) -> Nil
