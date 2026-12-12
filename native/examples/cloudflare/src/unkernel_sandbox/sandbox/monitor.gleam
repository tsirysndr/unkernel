//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// The dashboard's guest monitor: a server-sent event stream of samples,
//// each taken by the native worker's monitor.sh run in the container, every
//// 2.5 seconds, as js/workerd/dashboard.js streams them.

import cloudflare/container.{ExecOptions, StderrIgnore, StdinPipe, StdoutPipe}
import cloudflare/js
import cloudflare/stream.{type Source}
import cloudflare/timer
import cloudflare/worker.{type Response}
import gleam/javascript/promise.{type Promise}
import gleam/json.{type Json}
import gleam/option.{type Option, None, Some}
import gleam/string
import unkernel_sandbox/sandbox/sample
import unkernel_sandbox/sandbox/state.{type Sandbox}

const interval_ms = 2500

/// Streams samples until the client goes away or the container stops.
pub fn serve(sandbox: Sandbox) -> Response {
  let #(body, source) = stream.source()
  stream.enqueue(source, stream.encode_utf8(": connected\n\n"))
  let _ = loop(sandbox, source)
  worker.stream_response(body, "text/event-stream")
}

fn loop(sandbox: Sandbox, source: Source) -> Promise(Nil) {
  case stream.cancelled(source) || !container.running(sandbox.container) {
    True -> {
      stream.end(source)
      promise.resolve(Nil)
    }
    False -> {
      use data <- promise.await(sample(sandbox))
      stream.enqueue(
        source,
        stream.encode_utf8(
          "event: monitor\ndata: " <> json.to_string(data) <> "\n\n",
        ),
      )
      use _ <- promise.await(timer.sleep(interval_ms))
      loop(sandbox, source)
    }
  }
}

/// One sample, or the message the dashboard shows while the guest is not
/// ready.
fn sample(sandbox: Sandbox) -> Promise(Json) {
  use result <- promise.map(js.attempt(run(sandbox)))
  case result {
    Ok(Some(lines)) ->
      json.object([
        #("lines", json.array(lines, json.string)),
        #("time", json.int(js.now())),
      ])
    _ -> json.object([#("error", json.string("Waiting for guest monitor."))])
  }
}

/// Runs the script for one request line and parses its block.
fn run(sandbox: Sandbox) -> Promise(Option(List(String))) {
  let options =
    ExecOptions(
      ..container.exec_options(),
      stdin: Some(StdinPipe),
      stdout: Some(StdoutPipe),
      stderr: Some(StderrIgnore),
    )
  use process <- promise.await(container.exec(
    sandbox.container,
    ["/bin/sh", "-c", sandbox.monitor],
    options,
  ))
  use _ <- promise.await(case container.stdin(process) {
    Some(stdin) -> {
      let writer = stream.writer(stdin)
      use _ <- promise.await(stream.write(
        writer,
        stream.encode_utf8("sample\n"),
      ))
      stream.close(writer)
    }
    None -> promise.resolve(Nil)
  })
  use #(_, output) <- promise.map(container.output(process))
  sample.parse(stream.decode_utf8(output))
}
