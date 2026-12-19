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
        (name = "CPU", unsafeEval = void),
        (name = "TOKEN", fromEnvironment = "UNKERNEL_API_TOKEN"),
        (name = "MEMORY_MIB", fromEnvironment = "UNKERNEL_WORKERD_MEMORY_MIB"),
        (name = "CPUS", fromEnvironment = "UNKERNEL_WORKERD_CPUS"),
        (name = "SLOTS", fromEnvironment = "UNKERNEL_WORKERD_SLOTS"),
        (name = "NETWORK", fromEnvironment = "UNKERNEL_WORKERD_NETWORK"),
        (name = "MANAGED", fromEnvironment = "UNKERNEL_WORKERD_MANAGED"),
        (name = "ENROLL", service = "enroll"),
        (name = "CONTROL", service = "control"),
        (name = "IMPORTS", service = "imports"),
        (name = "IMAGES", service = "images"),
        (name = "DISK_NET", service = "disk-net"),
        (name = "VOLUMES", fromEnvironment = "UNKERNEL_WORKERD_VOLUMES"),
        (name = "WRITABLE_DISKS", json = embed "writable-disks.json"),
        (name = "CATALOG", json = embed "images.json"),
        (name = "MONITOR", text = embed "monitor.sh"),
        (name = "HERDER_SETUP", text = embed "herder-setup.sh"),
        (name = "HERDER_HELPER", data = embed "herder-control"),
        (name = "CAPACITY", service = "capacity"),
        (name = "REGISTRY", durableObjectNamespace = (className = "Registry")),
        (name = "SANDBOX", durableObjectNamespace = (className = "Sandbox"))
      ],
      durableObjectNamespaces = [
        (className = "Registry", uniqueKey = "unkernel-workerd-registry-v1", enableSql = true),
        (className = "Sandbox", uniqueKey = "unkernel-workerd-sandbox-v1", enableSql = true, preventEviction = true)
      ],
      durableObjectStorage = (localDisk = "do-storage")
    )),
    (name = "capacity", external = (address = "unix:capacity.sock", http = ())),
    (name = "enroll", external = (address = "unix:enroll.sock", http = ())),
    (name = "control", network = (allow = ["private","public"], tlsOptions = (trustBrowserCas = true))),
    (name = "disk-net", network = (allow = ["local","private","public"])),
    (name = "imports", disk = (path = "imports")),
    (name = "images", disk = (path = "images")),
    (name = "do-storage", disk = (path = "state", writable = true))
  ],
  sockets = [(name = "api", address = "127.0.0.1:7781", http = (), service = "api")]
);
