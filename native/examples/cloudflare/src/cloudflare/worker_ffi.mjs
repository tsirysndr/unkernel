// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Result$Ok, Result$Error } from "../gleam.mjs";
import { Option$Some, Option$None, Option$isSome, Option$Some$0 } from "../../gleam_stdlib/gleam/option.mjs";

const option = value => value === null || value === undefined ? Option$None() : Option$Some(value);

export const env_string = (env, name) => env[name] ? Option$Some(env[name]) : Option$None();
export const env_binding = (env, name) => env[name];
export const request_url = request => request.url;
export const request_method = request => request.method;
export const request_header = (request, name) => option(request.headers.get(name));
export const request_json = request => request.json().then(Result$Ok, () => Result$Error(undefined));
export const parse_url = text => new URL(text);
export const url_pathname = url => url.pathname;
export const url_param = (url, name) => option(url.searchParams.get(name));
export const url_has_param = (url, name) => url.searchParams.has(name);
export const json_value = json => json;
export const value_response = (body, status) => Response.json(body, { status });
export const text_response = (body, status, headers) =>
	new Response(Option$isSome(body) ? Option$Some$0(body) : null, { status, headers: Object.fromEntries(headers) });
export const websocket_response = client => new Response(null, { status: 101, webSocket: client });
export const response_status = response => response.status;
export const response_ok = response => response.ok;
export const response_json = response => response.json();
export const has_websocket = response => !!response.webSocket;
export function with_header(response, name, value) {
	const copy = new Response(response.body, response);
	copy.headers.set(name, value);
	return copy;
}
export const fetch = (url, method, headers) => globalThis.fetch(url, { method, headers: Object.fromEntries(headers) });
export const stream_response = (body, type) =>
	new Response(body, { headers: { "Content-Type": type, "Cache-Control": "no-store" } });
