<!--
SPDX-License-Identifier: GPL-2.0-or-later
Copyright (C) 2026 Tsiry Sandratraina
-->

# Gleam SDK

Requires Gleam and Erlang/OTP 27+. The SDK targets Erlang. In your app’s `gleam.toml`, add the local package under `[dependencies]`.

```toml
unkernel_sdk = { path = "/path/to/unkernel/native/sdk/gleam" }
```

Keep the adjacent `erlang/` directory in the checkout. Generate a key in **Dashboard → API keys** and set `UNKERNEL_API_KEY`. From this directory run `gleam run -m quickstart` to try commands, files, and a PTY. Pass `-- http://127.0.0.1:7782` to target a local gateway.

```gleam
import gleam/option.{Some}
import unkernel_sdk as sdk

pub fn run(api_key: String) {
  let client = sdk.client(api_key)
  let assert Ok(sandbox) = sdk.create(client, "build-box", Some("debian"))
  let assert Ok(Nil) = sdk.start(sandbox)
  sdk.exec(sandbox, "uname", ["-a"])
}
```

Use `sdk.pty(sandbox, cols, rows)` in the process that reads its frames. `pty_receive` returns `Output(BitArray)`, `Control(String)`, or `Closed(code, reason)`. Use `pty_send` for input, `pty_resize` to resize, and `pty_close` when done. See the [API reference](../README.md).
