//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Timers: delays and timeouts that clear their timer.

import gleam/javascript/promise.{type Promise}

/// Resolves after `ms` milliseconds.
@external(javascript, "./timer_ffi.mjs", "sleep")
pub fn sleep(ms: Int) -> Promise(Nil)

/// Resolves with the promise's value, or with `fallback` after `ms`
/// milliseconds, whichever comes first. The timer is cleared either way.
@external(javascript, "./timer_ffi.mjs", "race_timeout")
pub fn race_timeout(work: Promise(a), ms: Int, fallback: a) -> Promise(a)
