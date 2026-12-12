// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import cloudflare/container.{
  ExecOptions, Image, InstanceType, Resources, Snapshot, StartOptions,
  StderrCombined, StdinPipe,
}
import gleam/dynamic/decode
import gleam/json
import gleam/option.{None, Some}

pub fn start_options_image_test() {
  let options =
    StartOptions(
      Image(Some("registry/sandbox@sha256:1")),
      InstanceType("basic"),
      True,
      [
        #("profile", "sandbox"),
      ],
    )
  assert json.to_string(container.start_options_json(options))
    == "{\"instance\":\"basic\",\"enableInternet\":true,\"labels\":{\"profile\":\"sandbox\"},\"image\":\"registry/sandbox@sha256:1\"}"
}

pub fn start_options_snapshot_test() {
  let options =
    StartOptions(Snapshot("snap"), Resources(0.25, 1024, 8000), False, [])
  assert json.to_string(container.start_options_json(options))
    == "{\"instance\":{\"vcpu\":0.25,\"memoryMib\":1024,\"diskMb\":8000},\"enableInternet\":false,\"labels\":{},\"containerSnapshot\":{\"id\":\"snap\"}}"
  let missing = StartOptions(Image(None), InstanceType("lite"), True, [])
  assert json.to_string(container.start_options_json(missing))
    == "{\"instance\":\"lite\",\"enableInternet\":true,\"labels\":{}}"
}

pub fn exec_options_test() {
  let options =
    ExecOptions(
      ..container.exec_options(),
      stdin: Some(StdinPipe),
      stderr: Some(StderrCombined),
      pty: Some(#(80.0, 24.0)),
      env: Some([#("HOME", "/home/user")]),
      user: Some("user"),
    )
  let value = container.exec_options_value(options)
  let decoder = {
    use stdin <- decode.field("stdin", decode.string)
    use stderr <- decode.field("stderr", decode.string)
    use cols <- decode.subfield(["pty", "cols"], decode.float)
    use home <- decode.subfield(["env", "HOME"], decode.string)
    use user <- decode.field("user", decode.string)
    use stdout <- decode.optional_field("stdout", "unset", decode.string)
    decode.success(#(stdin, stderr, cols, home, user, stdout))
  }
  assert decode.run(value, decoder)
    == Ok(#("pipe", "combined", 80.0, "/home/user", "user", "unset"))
}
