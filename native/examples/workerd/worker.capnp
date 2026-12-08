# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [
    (name = "api", worker = (
      compatibilityDate = "2026-12-01",
      modules = [(name = "worker.js", esModule = embed "worker.js"),
                 (name = "kernel.wasm", wasm = embed "kernel.wasm")],
      bindings = [
        (name = "TOKEN", fromEnvironment = "UNKERNEL_API_TOKEN"),
        (name = "MEMORY_MIB", fromEnvironment = "UNKERNEL_WORKERD_MEMORY_MIB"),
        (name = "SLOTS", fromEnvironment = "UNKERNEL_WORKERD_SLOTS"),
        (name = "ALPINE", data = embed "alpine.erofs"),
        (name = "REGISTRY", durableObjectNamespace = (className = "Registry")),
        (name = "SANDBOX", durableObjectNamespace = (className = "Sandbox"))
      ],
      durableObjectNamespaces = [
        (className = "Registry", uniqueKey = "unkernel-workerd-registry-v1", enableSql = true),
        (className = "Sandbox", uniqueKey = "unkernel-workerd-sandbox-v1", enableSql = true, preventEviction = true)
      ],
      durableObjectStorage = (localDisk = "state")
    )),
    (name = "state", disk = (path = "state", writable = true))
  ],
  sockets = [(name = "api", address = "127.0.0.1:7781", http = (), service = "api")]
);
