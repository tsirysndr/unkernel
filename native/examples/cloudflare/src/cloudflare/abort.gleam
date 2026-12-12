//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// `AbortController` and `AbortSignal`.

pub type Controller

pub type Signal

/// `new AbortController()`.
@external(javascript, "./abort_ffi.mjs", "controller")
pub fn controller() -> Controller

/// The controller's signal.
@external(javascript, "./abort_ffi.mjs", "signal")
pub fn signal(controller: Controller) -> Signal

/// `controller.abort()`.
@external(javascript, "./abort_ffi.mjs", "abort")
pub fn abort(controller: Controller) -> Nil
