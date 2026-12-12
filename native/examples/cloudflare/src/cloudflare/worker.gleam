//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Workers runtime basics: the environment, `Request`, `Response`, URLs and
//// `fetch`.

import cloudflare/stream.{type ReadableStream}
import cloudflare/websocket.{type WebSocket}
import gleam/dynamic.{type Dynamic}
import gleam/javascript/promise.{type Promise}
import gleam/json.{type Json}
import gleam/option.{type Option}

/// The Worker's bindings, `env`.
pub type Env

pub type Request

pub type Response

/// A parsed `URL`.
pub type Url

/// A string variable or secret, `env[name]`, when it is set and not empty.
@external(javascript, "./worker_ffi.mjs", "env_string")
pub fn env_string(env: Env, name: String) -> Option(String)

/// Any binding, `env[name]`.
@external(javascript, "./worker_ffi.mjs", "env_binding")
pub fn env_binding(env: Env, name: String) -> Dynamic

/// `request.url`.
@external(javascript, "./worker_ffi.mjs", "request_url")
pub fn request_url(request: Request) -> String

/// `request.method`.
@external(javascript, "./worker_ffi.mjs", "request_method")
pub fn request_method(request: Request) -> String

/// `request.headers.get(name)`.
@external(javascript, "./worker_ffi.mjs", "request_header")
pub fn request_header(request: Request, name: String) -> Option(String)

/// `request.json()`, or an error when the body is not JSON.
@external(javascript, "./worker_ffi.mjs", "request_json")
pub fn request_json(request: Request) -> Promise(Result(Dynamic, Nil))

/// `new URL(text)`.
@external(javascript, "./worker_ffi.mjs", "parse_url")
pub fn parse_url(text: String) -> Url

/// `url.pathname`.
@external(javascript, "./worker_ffi.mjs", "url_pathname")
pub fn url_pathname(url: Url) -> String

/// `url.searchParams.get(name)`.
@external(javascript, "./worker_ffi.mjs", "url_param")
pub fn url_param(url: Url, name: String) -> Option(String)

/// `url.searchParams.has(name)`.
@external(javascript, "./worker_ffi.mjs", "url_has_param")
pub fn url_has_param(url: Url, name: String) -> Bool

/// `Response.json(value, { status })`.
pub fn json_response(body: Json, status: Int) -> Response {
  value_response(json_value(body), status)
}

@external(javascript, "./worker_ffi.mjs", "json_value")
fn json_value(body: Json) -> Dynamic

/// `Response.json(value, { status })` for any JSON-compatible value.
@external(javascript, "./worker_ffi.mjs", "value_response")
pub fn value_response(body: Dynamic, status: Int) -> Response

/// `new Response(body, { status, headers })`; no body when `None`.
@external(javascript, "./worker_ffi.mjs", "text_response")
pub fn text_response(
  body: Option(String),
  status: Int,
  headers: List(#(String, String)),
) -> Response

/// A `101 Switching Protocols` response handing over the client end of a
/// WebSocket pair.
/// A streaming response body with its content type, not cached.
@external(javascript, "./worker_ffi.mjs", "stream_response")
pub fn stream_response(body: ReadableStream, content_type: String) -> Response

@external(javascript, "./worker_ffi.mjs", "websocket_response")
pub fn websocket_response(client: WebSocket) -> Response

/// `response.status`.
@external(javascript, "./worker_ffi.mjs", "response_status")
pub fn response_status(response: Response) -> Int

/// `response.ok`.
@external(javascript, "./worker_ffi.mjs", "response_ok")
pub fn response_ok(response: Response) -> Bool

/// `response.json()`.
@external(javascript, "./worker_ffi.mjs", "response_json")
pub fn response_json(response: Response) -> Promise(Dynamic)

/// Whether the response carries a WebSocket.
@external(javascript, "./worker_ffi.mjs", "has_websocket")
pub fn has_websocket(response: Response) -> Bool

/// A copy of the response with one more header,
/// `new Response(response.body, response)`.
@external(javascript, "./worker_ffi.mjs", "with_header")
pub fn with_header(response: Response, name: String, value: String) -> Response

/// `fetch(url, { method, headers })`.
@external(javascript, "./worker_ffi.mjs", "fetch")
pub fn fetch(
  url: String,
  method: String,
  headers: List(#(String, String)),
) -> Promise(Response)
