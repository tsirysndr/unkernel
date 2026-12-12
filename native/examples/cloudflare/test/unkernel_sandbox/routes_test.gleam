// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import gleam/option.{None, Some}
import gleam/string
import unkernel_sandbox/routes

fn hex() -> String {
  string.repeat("ab12", 16)
}

pub fn ssh_machine_test() {
  assert routes.ssh_machine("/v1/ssh-machines/" <> hex()) == Some(hex())
  assert routes.ssh_machine("/v1/ssh-machines/" <> string.uppercase(hex()))
    == None
  assert routes.ssh_machine("/v1/ssh-machines/abc") == None
  assert routes.ssh_machine("/v1/ssh-machines/" <> hex() <> "/x") == None
}

pub fn machine_test() {
  let base = "/v1/machines/" <> hex()
  assert routes.machine(base) == Some(#(hex(), None))
  assert routes.machine(base <> "/terminals")
    == Some(#(hex(), Some("terminals")))
  assert routes.machine(base <> "/rex/dial") == Some(#(hex(), Some("rex/dial")))
  assert routes.machine(base <> "/tcp/22") == Some(#(hex(), Some("tcp/22")))
  assert routes.machine(base <> "/tcp/123456") == None
  assert routes.machine(base <> "/rex/other") == None
  assert routes.machine(base <> "/") == None
  assert routes.machine("/v1/machines/abc/logs") == None
}

pub fn suffix_test() {
  assert routes.rex_op("/v1/machines/x/rex/status") == Some("status")
  assert routes.rex_op("/v1/machines/x/rex/dial") == Some("dial")
  assert routes.rex_op("/v1/machines/x/rex") == None
  assert routes.tcp_port("/v1/machines/x/tcp/8080") == Some("8080")
  assert routes.tcp_port("/v1/machines/x/tcp/") == None
  assert routes.tcp_port("/v1/machines/x/tcp/8a") == None
}

pub fn port_test() {
  assert routes.valid_port("22") == Ok(22)
  assert routes.valid_port("065535") == Ok(65_535)
  assert routes.valid_port("0") == Error(Nil)
  assert routes.valid_port("65536") == Error(Nil)
}

pub fn session_test() {
  assert routes.valid_session("work-1")
  assert routes.valid_session("a" <> string.repeat("b", 31))
  assert !routes.valid_session("a" <> string.repeat("b", 32))
  assert !routes.valid_session("-work")
  assert !routes.valid_session("Work")
  assert !routes.valid_session("")
}
