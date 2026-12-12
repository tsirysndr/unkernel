//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Containers managed by a Durable Object (`ctx.container`, scheduling
//// policy `durable_object`): starting, executing processes, snapshots.

import cloudflare/abort.{type Signal}
import cloudflare/durable_object.{type State}
import cloudflare/js
import cloudflare/stream.{type Bytes, type ReadableStream, type WritableStream}
import gleam/dynamic.{type Dynamic}
import gleam/javascript/promise.{type Promise}
import gleam/json.{type Json}
import gleam/list
import gleam/option.{type Option, None, Some}

pub type Container

/// A process started with `exec`.
pub type Process

/// The size of the container.
pub type Instance {
  /// A named instance type: `lite`, `basic`, `standard-1` and so on.
  InstanceType(String)
  /// Custom resources.
  Resources(vcpu: Float, memory_mib: Int, disk_mb: Int)
}

/// What the container starts from.
pub type Source {
  /// An image, `container.images[name]`, or `None` for no image.
  Image(Option(String))
  /// A container snapshot by ID.
  Snapshot(String)
}

/// `container.start` options.
pub type StartOptions {
  StartOptions(
    source: Source,
    instance: Instance,
    enable_internet: Bool,
    labels: List(#(String, String)),
  )
}

/// Where a process reads its standard input from.
pub type Stdin {
  StdinPipe
  StdinStream(ReadableStream)
}

pub type Stdout {
  StdoutPipe
  StdoutIgnore
}

pub type Stderr {
  StderrPipe
  StderrIgnore
  /// Merged into standard output.
  StderrCombined
}

/// `container.exec` options; `None` leaves the platform default.
pub type ExecOptions {
  ExecOptions(
    stdin: Option(Stdin),
    stdout: Option(Stdout),
    stderr: Option(Stderr),
    /// A pseudo-terminal of `#(cols, rows)`.
    pty: Option(#(Float, Float)),
    env: Option(List(#(String, String))),
    user: Option(String),
    cwd: Option(String),
    signal: Option(Signal),
  )
}

/// A snapshot of the container's root file system.
pub type ContainerSnapshot {
  ContainerSnapshot(id: String, size: Int)
}

/// Exec options with every field at the platform default.
pub fn exec_options() -> ExecOptions {
  ExecOptions(None, None, None, None, None, None, None, None)
}

/// `ctx.container`.
@external(javascript, "./container_ffi.mjs", "container")
pub fn from_state(state: State) -> Container

/// `container.running`: true while starting too.
@external(javascript, "./container_ffi.mjs", "running")
pub fn running(container: Container) -> Bool

/// `container.images[name]`, the reference of a named image.
@external(javascript, "./container_ffi.mjs", "image")
pub fn image(container: Container, name: String) -> Option(String)

/// The JSON form of start options, as `container.start` takes them.
pub fn start_options_json(options: StartOptions) -> Json {
  let source = case options.source {
    Image(Some(reference)) -> [#("image", json.string(reference))]
    Image(None) -> []
    Snapshot(id) -> [
      #("containerSnapshot", json.object([#("id", json.string(id))])),
    ]
  }
  let instance = case options.instance {
    InstanceType(name) -> json.string(name)
    Resources(vcpu, memory_mib, disk_mb) ->
      json.object([
        #("vcpu", json.float(vcpu)),
        #("memoryMib", json.int(memory_mib)),
        #("diskMb", json.int(disk_mb)),
      ])
  }
  json.object(
    [
      #("instance", instance),
      #("enableInternet", json.bool(options.enable_internet)),
      #(
        "labels",
        json.object(
          list.map(options.labels, fn(l) { #(l.0, json.string(l.1)) }),
        ),
      ),
    ]
    |> list.append(source),
  )
}

/// `container.start(options)`; an error when it throws.
pub fn start(
  container: Container,
  options: StartOptions,
) -> Result(Nil, String) {
  do_start(container, js.from_json(start_options_json(options)))
}

@external(javascript, "./container_ffi.mjs", "start")
fn do_start(container: Container, options: Dynamic) -> Result(Nil, String)

/// `container.destroy()`.
@external(javascript, "./container_ffi.mjs", "destroy")
pub fn destroy(container: Container) -> Promise(Nil)

/// `container.snapshotContainer({ name })`.
pub fn snapshot_container(
  container: Container,
  name: String,
) -> Promise(ContainerSnapshot) {
  use #(id, size) <- promise.map(do_snapshot(container, name))
  ContainerSnapshot(id, size)
}

@external(javascript, "./container_ffi.mjs", "snapshot")
fn do_snapshot(container: Container, name: String) -> Promise(#(String, Int))

/// `container.setInactivityTimeout(ms)`.
@external(javascript, "./container_ffi.mjs", "set_inactivity_timeout")
pub fn set_inactivity_timeout(container: Container, ms: Int) -> Promise(Nil)

/// `container.interceptOutboundHttp(address, binding)`.
@external(javascript, "./container_ffi.mjs", "intercept_outbound_http")
pub fn intercept_outbound_http(
  container: Container,
  address: String,
  binding: Dynamic,
) -> Promise(Nil)

/// The options object `container.exec` takes.
pub fn exec_options_value(options: ExecOptions) -> Dynamic {
  let entries =
    [
      option.map(options.stdin, fn(stdin) {
        #("stdin", case stdin {
          StdinPipe -> dynamic.string("pipe")
          StdinStream(stream) -> js.coerce(stream)
        })
      }),
      option.map(options.stdout, fn(stdout) {
        #(
          "stdout",
          dynamic.string(case stdout {
            StdoutPipe -> "pipe"
            StdoutIgnore -> "ignore"
          }),
        )
      }),
      option.map(options.stderr, fn(stderr) {
        #(
          "stderr",
          dynamic.string(case stderr {
            StderrPipe -> "pipe"
            StderrIgnore -> "ignore"
            StderrCombined -> "combined"
          }),
        )
      }),
      option.map(options.pty, fn(size) {
        #(
          "pty",
          js.object([
            #("cols", dynamic.float(size.0)),
            #("rows", dynamic.float(size.1)),
          ]),
        )
      }),
      option.map(options.env, fn(env) {
        #(
          "env",
          js.object(list.map(env, fn(e) { #(e.0, dynamic.string(e.1)) })),
        )
      }),
      option.map(options.user, fn(user) { #("user", dynamic.string(user)) }),
      option.map(options.cwd, fn(cwd) { #("cwd", dynamic.string(cwd)) }),
      option.map(options.signal, fn(signal) { #("signal", js.coerce(signal)) }),
    ]
    |> option.values
  js.object(entries)
}

/// `container.exec(command, options)`; rejects when the process cannot start.
pub fn exec(
  container: Container,
  command: List(String),
  options: ExecOptions,
) -> Promise(Process) {
  do_exec(container, command, exec_options_value(options))
}

@external(javascript, "./container_ffi.mjs", "exec")
fn do_exec(
  container: Container,
  command: List(String),
  options: Dynamic,
) -> Promise(Process)

/// The process's standard input, when piped.
@external(javascript, "./container_ffi.mjs", "stdin")
pub fn stdin(process: Process) -> Option(WritableStream)

/// The process's standard output, when piped.
@external(javascript, "./container_ffi.mjs", "stdout")
pub fn stdout(process: Process) -> Option(ReadableStream)

/// The process's standard error, when piped separately.
@external(javascript, "./container_ffi.mjs", "stderr")
pub fn stderr(process: Process) -> Option(ReadableStream)

/// `process.exitCode`.
@external(javascript, "./container_ffi.mjs", "exit_code")
pub fn exit_code(process: Process) -> Promise(Int)

/// Calls `done` once the process exits or its exit status fails.
@external(javascript, "./container_ffi.mjs", "on_exit")
pub fn on_exit(process: Process, done: fn() -> Nil) -> Nil

/// `process.output()`: the exit status and standard output, buffered.
@external(javascript, "./container_ffi.mjs", "output")
pub fn output(process: Process) -> Promise(#(Int, Bytes))

/// `process.kill(signal)`.
@external(javascript, "./container_ffi.mjs", "kill")
pub fn kill(process: Process, signal: Int) -> Result(Nil, String)

/// `process.resize(cols, rows)`; an error without a terminal or out of range.
@external(javascript, "./container_ffi.mjs", "resize")
pub fn resize(process: Process, cols: Float, rows: Float) -> Result(Nil, String)
