// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import cloudflare/js
import gleam/dynamic
import gleam/dynamic/decode
import gleam/option.{None, Some}

pub fn number_test() {
  assert js.number_or(None, 80.0) == 80.0
  assert js.number_or(Some("0"), 80.0) == 80.0
  assert js.number_or(Some("abc"), 80.0) == 80.0
  assert js.number_or(Some("132"), 80.0) == 132.0
  assert js.safe_integer(None) == Ok(0)
  assert js.safe_integer(Some("12")) == Ok(12)
  assert js.safe_integer(Some("1.5")) == Error(Nil)
  assert js.safe_integer(Some("x")) == Error(Nil)
}

pub fn string_test() {
  assert js.length("héllo") == 5
  assert js.length("😀") == 2
  assert js.slice_from("abcdef", 2) == "cdef"
  assert js.slice_from("abcdef", -2) == "ef"
}

pub fn object_test() {
  let first = js.object([#("a", dynamic.int(1)), #("b", dynamic.int(2))])
  let merged = js.merge(first, js.object([#("b", dynamic.int(3))]))
  assert decode.run(merged, decode.at(["b"], decode.int)) == Ok(3)
  assert decode.run(merged, decode.at(["a"], decode.int)) == Ok(1)
  assert js.truthy(dynamic.string("")) == False
  assert js.truthy(dynamic.int(1))
}
