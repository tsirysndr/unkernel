// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import cloudflare/container.{InstanceType, Resources}
import gleam/option.{None, Some}
import unkernel_sandbox/config

pub fn profiles_test() {
  assert config.profiles("basic")
    == [
      #("basic", "sandbox"),
      #("gentoo-basic", "gentoo"),
      #("fedora-basic", "fedora"),
      #("slackware-basic", "slackware"),
      #("nixos-basic", "nixos"),
    ]
  assert config.image_for("standard-2", "nixos-2") == Some("nixos")
  assert config.image_for("standard-2", "standard-2") == Some("sandbox")
  assert config.image_for("standard-1", "nixos-2") == None
}

pub fn available_test() {
  assert config.available(None) == ["sandbox"]
  assert config.available(Some("sandbox,fedora,gentoo"))
    == ["sandbox", "fedora", "gentoo"]
}

pub fn instance_test() {
  assert config.instance_for("basic", "sandbox") == Resources(0.25, 1024, 6000)
  assert config.instance_for("basic", "nixos") == Resources(0.25, 1024, 10_000)
  assert config.instance_for("standard-1", "fedora")
    == InstanceType("standard-1")
  assert config.instance_for("standard-1", "nixos")
    == Resources(0.5, 4096, 10_000)
  assert config.instance_for("standard-2", "nixos")
    == InstanceType("standard-2")
  assert config.instance_for("lite", "sandbox") == InstanceType("lite")
}

pub fn sizes_test() {
  assert config.sizes("basic") == Ok(#(1024, 4000))
  assert config.sizes("standard-2") == Ok(#(6144, 12_000))
  assert config.sizes("lite") == Error(Nil)
}
