// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import gleam/option.{None, Some}
import unkernel_sandbox/protocol/frames

pub fn herdr_frame_test() {
  assert frames.herdr_frame(0, <<"hi":utf8>>) == <<0, "hi":utf8>>
  assert frames.herdr_frame(1, <<>>) == <<1>>
  assert frames.herdr_failure("no") == <<1, "no\n":utf8>>
}

pub fn marker_test() {
  assert frames.strip_marker(<<0x1e, "data":utf8>>) == Ok(<<"data":utf8>>)
  assert frames.strip_marker(<<0x1e>>) == Ok(<<>>)
  assert frames.strip_marker(<<"data":utf8>>) == Error(Nil)
  assert frames.strip_marker(<<>>) == Error(Nil)
}

pub fn messages_test() {
  assert frames.exit_message(127) == "exit:127"
  assert frames.rex_failure("gone") == "stderr:gone\n"
}

pub fn size_test() {
  assert frames.clamp_size(0.5) == 1.0
  assert frames.clamp_size(5000.0) == 1000.0
  assert frames.clamp_size(120.5) == 120.5
  assert frames.resize_size(0, 80.0) == 80.0
  assert frames.resize_size(-3, 80.0) == 1.0
  assert frames.resize_size(132, 80.0) == 132.0
}

pub fn herdr_command_test() {
  assert frames.herdr_command(Some("connect"), None)
    == Some(["/usr/local/bin/herdr-core", "connect"])
  assert frames.herdr_command(Some("connect"), Some("w"))
    == Some(["/usr/local/bin/herdr-core", "connect", "--session", "w"])
  assert frames.herdr_command(Some("platform"), None) == Some(["uname", "-sm"])
  assert frames.herdr_command(Some("other"), None) == None
  assert frames.herdr_command(None, None) == None
}
