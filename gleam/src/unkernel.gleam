// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 unkernel contributors
import gleam/javascript/array.{type Array}
import gleam/javascript/promise.{type Promise}

pub type Options

pub type Kernel

pub type Termination {
  Exited(code: Int)
  Signaled(signal: Int)
}

pub type ExecResult {
  ExecResult(stdout: String, stderr: String, termination: Termination)
}

@external(javascript, "./unkernel_ffi.mjs", "options")
pub fn options() -> Options

@external(javascript, "./unkernel_ffi.mjs", "withMemory")
pub fn with_memory(options: Options, mib: Int) -> Options

@external(javascript, "./unkernel_ffi.mjs", "withDistro")
pub fn with_distro(options: Options, image_path: String) -> Options

@external(javascript, "./unkernel_ffi.mjs", "boot")
pub fn boot(options: Options) -> Promise(Kernel)

@external(javascript, "./unkernel_ffi.mjs", "stop")
pub fn stop(kernel: Kernel) -> Promise(Nil)

/// Stop the kernel after the callback settles, including on failure.
@external(javascript, "./unkernel_ffi.mjs", "withKernel")
pub fn with_kernel(
  options: Options,
  run: fn(Kernel) -> Promise(a),
) -> Promise(a)

pub fn exec(
  kernel: Kernel,
  file: String,
  args: List(String),
) -> Promise(ExecResult) {
  args
  |> array.from_list
  |> exec_raw(kernel, file, Exited, Signaled, ExecResult)
}

@external(javascript, "./unkernel_ffi.mjs", "exec")
fn exec_raw(
  args: Array(String),
  kernel: Kernel,
  file: String,
  exited: fn(Int) -> Termination,
  signaled: fn(Int) -> Termination,
  result: fn(String, String, Termination) -> ExecResult,
) -> Promise(ExecResult)
