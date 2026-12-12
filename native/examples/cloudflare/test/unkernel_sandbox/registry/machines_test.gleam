// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import gleam/string
import unkernel_sandbox/registry/machines

pub fn sanitize_test() {
  assert machines.sanitize("standard-1") == "standard-1"
  assert machines.sanitize("x'; DROP TABLE machines;--") == "xmachines--"
}

pub fn random_id_test() {
  let id = machines.random_id()
  assert string.length(id) == 32
  assert !string.contains(id, "-")
}
