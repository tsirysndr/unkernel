//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Shared responses.

import cloudflare/worker.{type Response}
import gleam/json
import gleam/option.{None, Some}

/// `{ "error": message }` with a status.
pub fn failure(status: Int, message: String) -> Response {
  worker.json_response(json.object([#("error", json.string(message))]), status)
}

/// A response without a body.
pub fn empty(status: Int) -> Response {
  worker.text_response(None, status, [])
}

/// A plain-text response.
pub fn text(status: Int, body: String) -> Response {
  worker.text_response(Some(body), status, [])
}
