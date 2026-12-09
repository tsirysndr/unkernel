# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
defmodule Unkernel do
  @moduledoc "Manage Unkernel sandboxes and open interactive guest PTYs."
  defmodule Sandbox do
    @enforce_keys [:client, :key]
    defstruct [:client, :key]
  end

  def client(options \\ []) do
    api_key = Keyword.get_lazy(options, :api_key, fn -> System.fetch_env!("UNKERNEL_API_KEY") end)
    base_url = Keyword.get(options, :base_url, "https://ssh.tsiry-sandratraina.com")
    :unkernel_sdk_core.client(api_key, base_url)
  end

  def list(client), do: request(client, "GET", "")

  def create(client, name, options \\ []) do
    body = %{name: name, os: Keyword.get(options, :os)}

    with {:ok, %{"key" => key}} <- request(client, "POST", "", body),
         do: {:ok, sandbox(client, key)}
  end

  def get(client, name) do
    with {:ok, %{"key" => key}} <- request(client, "GET", "/by-name/" <> segment(name)),
         do: {:ok, sandbox(client, key)}
  end

  def sandbox(client, key), do: %Sandbox{client: client, key: key}
  def info(sandbox), do: call(sandbox, "GET", "")
  def start(sandbox), do: call(sandbox, "POST", "/start")
  def stop(sandbox), do: call(sandbox, "POST", "/stop")
  def restart(sandbox), do: call(sandbox, "POST", "/restart")

  def delete(sandbox) do
    with {:ok, %{"instance" => instance}} when is_binary(instance) <- info(sandbox) do
      call(sandbox, "DELETE", "/instances/" <> segment(instance))
    else
      {:ok, _} -> {:error, {:http, 409}}
      error -> error
    end
  end

  def exec(sandbox, command, args \\ [], options \\ []) do
    body = options |> Keyword.take([:cwd, :env, :stdin, :timeout_ms]) |> Map.new()
    call(sandbox, "POST", "/exec", Map.merge(body, %{command: command, args: args}))
  end

  def read_file(sandbox, path) do
    with {:ok, %{"data" => data}} <- call(sandbox, "GET", file_path(path)),
         do: Base.decode64(data)
  end

  def write_file(sandbox, path, bytes) do
    call(sandbox, "PUT", file_path(path), %{data: Base.encode64(bytes)})
  end

  @doc "Open a PTY owned by the calling process. Read its frames from that process."
  def pty(sandbox, options \\ []) do
    :unkernel_sdk_core.open_pty(
      sandbox.client,
      sandbox.key,
      Keyword.get(options, :cols, 80),
      Keyword.get(options, :rows, 24)
    )
  end

  defdelegate pty_send(pty, bytes), to: :unkernel_sdk_core
  defdelegate pty_resize(pty, cols, rows), to: :unkernel_sdk_core
  defdelegate pty_receive(pty, timeout_ms), to: :unkernel_sdk_core
  defdelegate pty_close(pty), to: :unkernel_sdk_core

  defp segment(value), do: :unkernel_sdk_core.segment(value)
  defp file_path(path), do: "/files?path=" <> segment(path)

  defp call(%Sandbox{client: client, key: key}, method, suffix, body \\ nil) do
    request(client, method, "/" <> segment(key) <> suffix, body)
  end

  defp request(client, method, path, body \\ nil) do
    encoded = if is_nil(body), do: "", else: JSON.encode!(body)

    with {:ok, payload} <- :unkernel_sdk_core.request(client, method, path, encoded),
         do: JSON.decode(payload)
  end
end
