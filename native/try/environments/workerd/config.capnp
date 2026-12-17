# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
using Workerd = import "/workerd/workerd.capnp";

const app :Workerd.Config = (
  services = [(name = "app", worker = (
    compatibilityDate = "2026-12-01",
    modules = [(name = "worker.js", esModule = embed "worker.js")]
  ))],
  sockets = [(name = "http", address = "127.0.0.1:8000", http = (), service = "app")]
);
