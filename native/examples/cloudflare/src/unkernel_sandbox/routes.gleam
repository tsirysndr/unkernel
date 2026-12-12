//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The machine API's paths and the parameters checked on them.

import gleam/int
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string

fn is_hex(text: String, length: Int) -> Bool {
  string.length(text) == length
  && list.all(string.to_graphemes(text), fn(c) {
    string.contains("0123456789abcdef", c)
  })
}

fn is_digits(text: String, min: Int, max: Int) -> Bool {
  let n = string.length(text)
  n >= min
  && n <= max
  && list.all(string.to_graphemes(text), fn(c) {
    string.contains("0123456789", c)
  })
}

/// The owner of `/v1/ssh-machines/OWNER`, 64 hex digits.
pub fn ssh_machine(path: String) -> Option(String) {
  case path {
    "/v1/ssh-machines/" <> owner ->
      case is_hex(owner, 64) {
        True -> Some(owner)
        False -> None
      }
    _ -> None
  }
}

fn machine_op(op: String) -> Bool {
  case op {
    "terminals" | "logs" | "start" | "stop" | "restart" | "purge" | "herdr" ->
      True
    "rex/status" | "rex/dial" -> True
    "tcp/" <> port -> is_digits(port, 1, 5)
    _ -> False
  }
}

/// The instance and operation of `/v1/machines/INSTANCE[/OPERATION]`.
pub fn machine(path: String) -> Option(#(String, Option(String))) {
  case path {
    "/v1/machines/" <> rest -> {
      let instance = string.slice(rest, 0, 64)
      let op = string.drop_start(rest, 64)
      case is_hex(instance, 64), op {
        True, "" -> Some(#(instance, None))
        True, "/" <> op ->
          case machine_op(op) {
            True -> Some(#(instance, Some(op)))
            False -> None
          }
        _, _ -> None
      }
    }
    _ -> None
  }
}

fn last_two(path: String) -> #(String, String) {
  case list.reverse(string.split(path, "/")) {
    [last, before, ..] -> #(before, last)
    _ -> #("", "")
  }
}

/// The Rex operation of a path ending in `/rex/status` or `/rex/dial`.
pub fn rex_op(path: String) -> Option(String) {
  case last_two(path) {
    #("rex", "status") -> Some("status")
    #("rex", "dial") -> Some("dial")
    _ -> None
  }
}

/// The port digits of a path ending in `/tcp/DIGITS`.
pub fn tcp_port(path: String) -> Option(String) {
  case last_two(path) {
    #("tcp", digits) ->
      case is_digits(digits, 1, string.length(digits)) {
        True -> Some(digits)
        False -> None
      }
    _ -> None
  }
}

/// A TCP port from 1 to 65535.
pub fn valid_port(digits: String) -> Result(Int, Nil) {
  case int.parse(digits) {
    Ok(port) if port > 0 && port <= 65_535 -> Ok(port)
    _ -> Error(Nil)
  }
}

/// A Herdr session name: a lower-case letter or digit, then up to 31 of
/// those, `_`, `.` or `-`.
pub fn valid_session(name: String) -> Bool {
  case string.pop_grapheme(name) {
    Ok(#(first, rest)) ->
      string.contains("abcdefghijklmnopqrstuvwxyz0123456789", first)
      && string.length(rest) <= 31
      && list.all(string.to_graphemes(rest), fn(c) {
        string.contains("abcdefghijklmnopqrstuvwxyz0123456789_.-", c)
      })
    Error(_) -> False
  }
}
