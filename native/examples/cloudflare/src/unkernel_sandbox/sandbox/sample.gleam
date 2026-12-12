//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The guest monitor's sample format (native/crates/api/src/monitor.sh).

import gleam/option.{type Option, None, Some}
import gleam/string

/// The lines between the script's UKMON_BEGIN and UKMON_END markers.
pub fn parse(output: String) -> Option(List(String)) {
  case string.split_once(output, "UKMON_BEGIN\n") {
    Ok(#(_, rest)) ->
      case string.split_once(rest, "UKMON_END\n") {
        Ok(#(body, _)) -> Some(string.split(string.trim_end(body), "\n"))
        Error(_) -> None
      }
    Error(_) -> None
  }
}
