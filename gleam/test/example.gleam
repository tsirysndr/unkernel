// SPDX-License-Identifier: MIT
// Copyright (C) 2026 unkernel contributors
import gleam/io
import gleam/javascript/promise
import unkernel

pub fn main() {
  unkernel.options()
  |> unkernel.with_memory(256)
  |> unkernel.with_kernel(fn(vm) {
    vm
    |> unkernel.exec("uname", ["-m"])
    |> promise.map(fn(result) {
      assert result.termination == unkernel.Exited(0)
      assert result.stdout == "aarch64\n"
      io.print(result.stdout)
    })
  })
}
