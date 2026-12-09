# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
defmodule UnkernelSdk.MixProject do
  use Mix.Project

  def project do
    [
      app: :unkernel_sdk,
      version: "0.1.0",
      elixir: "~> 1.18",
      deps: [{:unkernel_sdk_core, path: "../erlang"}]
    ]
  end
end
