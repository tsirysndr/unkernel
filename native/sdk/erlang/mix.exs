# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
defmodule UnkernelSdkCore.MixProject do
  use Mix.Project
  def project do
    [app: :unkernel_sdk_core, version: "0.1.0", deps: [{:gun, "~> 2.2"}]]
  end
  def application, do: [extra_applications: [:public_key, :ssl]]
end
