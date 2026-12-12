//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// A mutable cell, for the in-memory state a Durable Object keeps between
//// requests.

pub type Ref(a)

@external(javascript, "./ref_ffi.mjs", "make")
pub fn new(value: a) -> Ref(a)

@external(javascript, "./ref_ffi.mjs", "get")
pub fn get(ref: Ref(a)) -> a

@external(javascript, "./ref_ffi.mjs", "set")
pub fn set(ref: Ref(a), value: a) -> Nil

/// Applies `f` to the value in place.
pub fn update(ref: Ref(a), f: fn(a) -> a) -> Nil {
  set(ref, f(get(ref)))
}
