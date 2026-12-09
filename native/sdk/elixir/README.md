<!--
SPDX-License-Identifier: GPL-2.0-or-later
Copyright (C) 2026 Tsiry Sandratraina
-->

# Elixir SDK

Requires Elixir 1.18+ and Erlang/OTP 27+. Add `{:unkernel_sdk, path: "/path/to/unkernel/native/sdk/elixir"}` to your Mix dependencies. Keep the adjacent `erlang/` directory in the checkout.

Generate a key in **Dashboard → API keys** and set `UNKERNEL_API_KEY`. From this directory run `mix deps.get && mix run examples/quickstart.exs` to try commands, files, and a PTY. Set `UNKERNEL_BASE_URL` to run the example against a development gateway.

```elixir
client = Unkernel.client()
{:ok, sandbox} = Unkernel.create(client, "build-box", os: "debian")
{:ok, nil} = Unkernel.start(sandbox)
{:ok, %{"stdout" => stdout}} = Unkernel.exec(sandbox, "uname", ["-a"])
IO.write(stdout)
{:ok, nil} = Unkernel.stop(sandbox)
```

Use `Unkernel.pty(sandbox, cols: 80, rows: 24)` in the process that will read the PTY. `pty_receive/2` returns binary output, JSON control text, or a close event. Send bytes with `pty_send/2`, resize with `pty_resize/3`, and close with `pty_close/1`. See the [API reference](../README.md).
