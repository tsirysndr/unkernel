//// SPDX-License-Identifier: MIT
//// Copyright (C) 2026 Tsiry Sandratraina
////
//// Constants, the profiles each Worker serves and the size of their
//// containers.

import cloudflare/container.{type Instance, InstanceType, Resources}
import gleam/list
import gleam/option.{type Option, None, Some}
import gleam/string

/// Reported by the Worker, the Registry and each Sandbox, to tell code
/// versions apart.
pub const code = "2026-12-11.4"

pub const hour = 3_600_000

pub const day = 86_400_000

/// Back up and stop a container this long after its last session closed.
pub const idle_ms = 1_800_000

/// The helper `DirectoryBackup` runs, at the version of `@cloudflare/sandbox`.
/// The image carries it; containers from older images get the copy in R2.
pub const shim = "/usr/local/bin/sandbox-shim"

pub const shim_object = "tools/sandbox-shim-1.0.3"

/// The distributions served under `DISTRO-SUFFIX`, besides Debian.
pub const distros = ["gentoo", "fedora", "slackware", "nixos"]

/// The environment of the user's processes.
pub fn user_env() -> List(#(String, String)) {
  [
    #("HOME", "/home/user"),
    #("USER", "user"),
    #("LOGNAME", "user"),
    #("SHELL", "/bin/bash"),
    #("LANG", "C.UTF-8"),
    #("TERM", "xterm-256color"),
  ]
}

/// The profile suffix of an instance type: `fedora-basic`, `nixos-2`.
pub fn suffix(instance: String) -> String {
  case instance {
    "basic" -> "basic"
    "standard-1" -> "1"
    "standard-2" -> "2"
    _ -> "undefined"
  }
}

/// The profiles a Worker serves, with their image names in wrangler.jsonc:
/// Debian under the instance type's name, the others under DISTRO-SUFFIX.
pub fn profiles(instance: String) -> List(#(String, String)) {
  [
    #(instance, "sandbox"),
    ..list.map(distros, fn(distro) {
      #(distro <> "-" <> suffix(instance), distro)
    })
  ]
}

/// The image of a profile on this Worker.
pub fn image_for(instance: String, guest: String) -> Option(String) {
  case list.key_find(profiles(instance), guest) {
    Ok(image) -> Some(image)
    Error(_) -> None
  }
}

/// The images this deployment carries (`IMAGES` in wrangler.jsonc).
pub fn available(images: Option(String)) -> List(String) {
  string.split(option.unwrap(images, "sandbox"), ",")
}

/// The resources of an instance type.
pub fn resources(instance: String) -> Result(#(Float, Int, Int), Nil) {
  case instance {
    "basic" -> Ok(#(0.25, 1024, 4000))
    "standard-1" -> Ok(#(0.5, 4096, 8000))
    "standard-2" -> Ok(#(1.0, 6144, 12_000))
    _ -> Error(Nil)
  }
}

/// The disk an image needs, in MB.
pub fn image_disk_mb(image: String) -> Int {
  case image {
    "sandbox" | "fedora" -> 6000
    "gentoo" | "slackware" -> 8000
    "nixos" -> 10_000
    _ -> 0
  }
}

/// The instance to start an image on: the instance type, or the same vCPU
/// and memory with a larger disk when the image does not fit its disk
/// (Gentoo, Slackware and NixOS exceed basic's 4 GB).
pub fn instance_for(instance: String, image: String) -> Instance {
  case resources(instance) {
    Ok(#(vcpu, memory_mib, disk_mb)) ->
      case image_disk_mb(image) > disk_mb {
        True -> Resources(vcpu, memory_mib, image_disk_mb(image))
        False -> InstanceType(instance)
      }
    Error(_) -> InstanceType(instance)
  }
}

/// Memory in MiB and disk in MB, as the machine API reports them.
pub fn sizes(instance: String) -> Result(#(Int, Int), Nil) {
  case resources(instance) {
    Ok(#(_, memory_mib, disk_mb)) -> Ok(#(memory_mib, disk_mb))
    Error(_) -> Error(Nil)
  }
}
