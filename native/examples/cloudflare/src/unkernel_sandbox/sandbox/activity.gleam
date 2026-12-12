//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Activity and the alarm that enforces the idle and daily limits.

import cloudflare/durable_object
import cloudflare/js
import gleam/dynamic
import gleam/int
import gleam/javascript/promise.{type Promise}
import gleam/option.{None, Some}
import unkernel_sandbox/lease
import unkernel_sandbox/sandbox/state.{type Sandbox}

/// Records activity and keeps the alarm armed for the idle and daily limits.
pub fn touch(sandbox: Sandbox) -> Promise(Nil) {
  let storage = sandbox.storage
  use _ <- promise.await(durable_object.put(
    storage,
    "active",
    dynamic.int(js.now()),
  ))
  use lease <- promise.await(lease.load(storage, None, False))
  let next = int.min(js.now() + 60_000, lease.deadline)
  use pending <- promise.await(durable_object.get_alarm(storage))
  case pending {
    Some(time) if time <= next -> promise.resolve(Nil)
    _ -> durable_object.set_alarm(storage, next)
  }
}
