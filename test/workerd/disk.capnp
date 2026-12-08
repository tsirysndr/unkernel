# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "test", worker = (
      compatibilityDate = "2026-12-01",
      modules = [(name = "disk.js", esModule = embed "disk.js")],
      bindings = [(name = "DISKS", durableObjectNamespace = (className = "Sandbox"))],
      durableObjectNamespaces = [(className = "Sandbox", uniqueKey = "unkernel-disk-test-v1", enableSql = true)],
      durableObjectStorage = (localDisk = "state")
    )),
    (name = "state", disk = (path = "state", writable = true))
  ],
  sockets = [(name = "test", address = "127.0.0.1:0", http = (), service = "test")]
);
