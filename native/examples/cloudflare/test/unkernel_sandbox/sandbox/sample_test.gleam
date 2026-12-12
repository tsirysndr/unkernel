// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import gleam/option.{None, Some}
import gleeunit/should
import unkernel_sandbox/sandbox/sample

pub fn parse_block_test() {
  sample.parse(
    "\nUKMON_READY\nUKMON_BEGIN\nSYS\tLinux 6.1\thost\nCPU 1 2 3\nUKMON_END\n",
  )
  |> should.equal(Some(["SYS\tLinux 6.1\thost", "CPU 1 2 3"]))
}

pub fn parse_incomplete_test() {
  sample.parse("UKMON_BEGIN\nSYS\tx\n") |> should.equal(None)
  sample.parse("") |> should.equal(None)
}
