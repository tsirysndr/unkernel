//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The pure parts of the guest WebSocket protocols: Herdr frames and
//// commands, the forward marker, failure payloads and terminal sizes.

import gleam/float
import gleam/int
import gleam/option.{type Option, None, Some}

/// A Herdr frame: the stream tag (0 stdout, 1 stderr), then the bytes.
pub fn herdr_frame(tag: Int, chunk: BitArray) -> BitArray {
  <<tag, chunk:bits>>
}

/// The bytes after the forward relay's record separator (0x1e), which it
/// prints once the guest connection is up.
pub fn strip_marker(chunk: BitArray) -> Result(BitArray, Nil) {
  case chunk {
    <<0x1e, rest:bits>> -> Ok(rest)
    _ -> Error(Nil)
  }
}

/// The text that ends a Rex or Herdr stream.
pub fn exit_message(code: Int) -> String {
  "exit:" <> int.to_string(code)
}

/// A failed guest operation's error, as a Herdr stderr frame.
pub fn herdr_failure(message: String) -> BitArray {
  herdr_frame(1, <<message:utf8, "\n":utf8>>)
}

/// A failed guest operation's error, as Rex stderr text.
pub fn rex_failure(message: String) -> String {
  "stderr:" <> message <> "\n"
}

/// A terminal dimension between 1 and 1000.
pub fn clamp_size(size: Float) -> Float {
  float.min(1000.0, float.max(1.0, size))
}

/// A resize request's dimension: 0 means the fallback.
pub fn resize_size(size: Int, fallback: Float) -> Float {
  case size {
    0 -> fallback
    _ -> clamp_size(int.to_float(size))
  }
}

/// The command of a Herdr operation (`connect` with an optional session,
/// `version`, `platform`, `locate`).
pub fn herdr_command(
  op: Option(String),
  session: Option(String),
) -> Option(List(String)) {
  case op {
    Some("connect") ->
      Some(case session {
        Some(name) -> [
          "/usr/local/bin/herdr-core",
          "connect",
          "--session",
          name,
        ]
        None -> ["/usr/local/bin/herdr-core", "connect"]
      })
    Some("version") -> Some(["/usr/local/bin/herdr-core", "--version"])
    Some("platform") -> Some(["uname", "-sm"])
    Some("locate") -> Some(["sh", "-c", "command -v herdr-core || exit 127"])
    _ -> None
  }
}
