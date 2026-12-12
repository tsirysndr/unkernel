//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Today's running-time allowance; the first claim of a UTC day starts it.

import cloudflare/durable_object.{type Storage}
import cloudflare/js
import gleam/dynamic.{type Dynamic}
import gleam/dynamic/decode.{type Decoder}
import gleam/javascript/promise.{type Promise}
import gleam/option.{type Option, None, Some}
import unkernel_sandbox/config

pub type Lease {
  Lease(day: Int, deadline: Int, seconds: Int)
}

/// The UTC day number of a time.
pub fn day_of(now: Int) -> Int {
  now / config.day
}

/// The lease to use at `now`: the stored one when it is today's, else a new
/// one starting now. The new allowance is `seconds`, else the stored one's,
/// else an hour. The second element says whether the lease is new.
pub fn current(
  stored: Option(Lease),
  now: Int,
  seconds: Option(Int),
) -> #(Lease, Bool) {
  let today = day_of(now)
  case stored {
    Some(lease) if lease.day == today -> #(lease, False)
    _ -> {
      let seconds = case seconds, stored {
        Some(seconds), _ -> seconds
        None, Some(lease) -> lease.seconds
        None, None -> 3600
      }
      #(Lease(today, now + seconds * 1000, seconds), True)
    }
  }
}

/// Whole seconds left before the deadline, rounded up; never negative.
pub fn remaining_seconds(lease: Lease, now: Int) -> Int {
  case lease.deadline - now {
    left if left > 0 -> { left + 999 } / 1000
    _ -> 0
  }
}

pub fn decoder() -> Decoder(Lease) {
  use day <- decode.field("day", decode.int)
  use deadline <- decode.field("deadline", decode.int)
  use seconds <- decode.field("seconds", decode.int)
  decode.success(Lease(day, deadline, seconds))
}

pub fn to_dynamic(lease: Lease) -> Dynamic {
  js.object([
    #("day", dynamic.int(lease.day)),
    #("deadline", dynamic.int(lease.deadline)),
    #("seconds", dynamic.int(lease.seconds)),
  ])
}

/// Today's lease from storage; a claim stores a new one.
pub fn load(
  storage: Storage,
  seconds: Option(Int),
  claim: Bool,
) -> Promise(Lease) {
  use stored <- promise.await(durable_object.get_as(storage, "lease", decoder()))
  let #(lease, new) = current(stored, js.now(), seconds)
  case new && claim {
    True ->
      promise.map(
        durable_object.put(storage, "lease", to_dynamic(lease)),
        fn(_) { lease },
      )
    False -> promise.resolve(lease)
  }
}
