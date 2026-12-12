// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import gleam/option.{None, Some}
import unkernel_sandbox/lease.{Lease}

const day = 86_400_000

pub fn current_test() {
  let now = 20_000 * day + 5000
  let today = Lease(20_000, now + 1000, 60)
  assert lease.current(Some(today), now, Some(7200)) == #(today, False)
  let yesterday = Lease(19_999, now - day, 600)
  assert lease.current(Some(yesterday), now, None)
    == #(Lease(20_000, now + 600_000, 600), True)
  assert lease.current(Some(yesterday), now, Some(30))
    == #(Lease(20_000, now + 30_000, 30), True)
  assert lease.current(None, now, None)
    == #(Lease(20_000, now + 3_600_000, 3600), True)
}

pub fn remaining_test() {
  let lease = Lease(1, 10_000, 10)
  assert lease.remaining_seconds(lease, 10_000) == 0
  assert lease.remaining_seconds(lease, 12_000) == 0
  assert lease.remaining_seconds(lease, 9999) == 1
  assert lease.remaining_seconds(lease, 8000) == 2
  assert lease.remaining_seconds(lease, 7999) == 3
}
