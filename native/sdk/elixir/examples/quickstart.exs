# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
client =
  Unkernel.client(
    base_url: System.get_env("UNKERNEL_BASE_URL", "https://ssh.tsiry-sandratraina.com")
  )

{:ok, sandbox} = Unkernel.create(client, "sdk-demo")
{:ok, nil} = Unkernel.start(sandbox)

{:ok, nil} = Unkernel.write_file(sandbox, "/tmp/sdk-demo.txt", "hello from Elixir\n")

{:ok, %{"stdout" => stdout, "exit_code" => 0}} =
  Unkernel.exec(sandbox, "cat", ["/tmp/sdk-demo.txt"], timeout_ms: 120_000)

IO.write(stdout)
{:ok, content} = Unkernel.read_file(sandbox, "/tmp/sdk-demo.txt")
IO.write(content)

{:ok, terminal} = Unkernel.pty(sandbox, cols: 80, rows: 24)

try do
  {:ok, {:control, ready}} = Unkernel.pty_receive(terminal, 125_000)
  %{"type" => "ready"} = JSON.decode!(ready)
  Unkernel.pty_resize(terminal, 100, 30)
  Unkernel.pty_send(terminal, "stty size; exit\r")

  drain = fn drain ->
    case Unkernel.pty_receive(terminal, 10_000) do
      {:ok, {:output, bytes}} ->
        IO.binwrite(bytes)
        drain.(drain)

      {:ok, {:control, _}} ->
        drain.(drain)

      {:ok, {:closed, 1000, _}} ->
        :ok

      other ->
        raise "PTY disconnected: #{inspect(other)}"
    end
  end

  drain.(drain)
after
  Unkernel.pty_close(terminal)
end

{:ok, nil} = Unkernel.stop(sandbox)
