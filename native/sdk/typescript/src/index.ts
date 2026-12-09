// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Buffer } from "node:buffer";
import WebSocket from "ws";

export interface SandboxInfo {
  key: string;
  instance: string | null;
  sdk_name: string | null;
  name: string | null;
  os: string;
  state: string;
  cpus: number | null;
  memory_mib: number | null;
  disk_bytes: number | null;
}

export interface ExecOptions {
  cwd?: string;
  env?: Record<string, string>;
  stdin?: string;
  timeout_ms?: number;
}

export interface ExecResult {
  stdout: string;
  stderr: string;
  exit_code: number | null;
  signal: number | null;
}

export class SandboxError extends Error {
  constructor(readonly status: number) {
    super("Unkernel sandbox API returned HTTP " + status);
    this.name = "SandboxError";
  }
}

const root = "/v1/workspaces/sdk/sandboxes";

export class Client {
  #token: string;
  #origin: string;

  constructor({ apiKey = process.env.UNKERNEL_API_KEY, baseUrl = "https://ssh.tsiry-sandratraina.com" }: {
    apiKey?: string; baseUrl?: string;
  } = {}) {
    if (!apiKey) throw new Error("Set UNKERNEL_API_KEY or pass apiKey");
    const url = new URL(baseUrl);
    if (!["https:", "http:"].includes(url.protocol) || url.username || url.password)
      throw new Error("Pass an HTTP(S) gateway URL");
    this.#token = apiKey;
    this.#origin = url.origin;
  }

  async request<T>(path: string, method = "GET", body?: unknown): Promise<T> {
    const url = new URL(this.#origin);
    const query = path.indexOf("?");
    url.pathname = query < 0 ? path : path.slice(0, query);
    if (query >= 0) url.search = path.slice(query + 1);
    const headers: Record<string, string> = { Authorization: "Bearer " + this.#token };
    if (body !== undefined) headers["Content-Type"] = "application/json";
    const response = await fetch(url, {
      method, headers, body: body === undefined ? undefined : JSON.stringify(body),
      redirect: "error", signal: AbortSignal.timeout(140_000),
    });
    if (!response.ok) throw new SandboxError(response.status);
    return (response.status === 204 ? undefined : await response.json()) as T;
  }

  list(): Promise<SandboxInfo[]> { return this.request(root); }

  async create(name: string, options: { os?: string } = {}): Promise<Sandbox> {
    const info = await this.request<SandboxInfo>(root, "POST", { name, os: options.os });
    return new Sandbox(this, info.key);
  }

  async get(name: string): Promise<Sandbox> {
    const info = await this.request<SandboxInfo>(root + "/by-name/" + encodeURIComponent(name));
    return new Sandbox(this, info.key);
  }

  sandbox(key: string): Sandbox { return new Sandbox(this, key); }

  /** Open the kwtty WebSocket. Binary frames are terminal data. Text frames are JSON control events. */
  openPty(key: string, size: { cols?: number; rows?: number }): WebSocket {
    const url = new URL(root + "/" + encodeURIComponent(key) + "/pty", this.#origin);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    url.search = new URLSearchParams({ cols: String(size.cols ?? 80), rows: String(size.rows ?? 24) }).toString();
    return new WebSocket(url, "kwtty", {
      headers: { Authorization: "Bearer " + this.#token }, followRedirects: false,
      handshakeTimeout: 20_000, maxPayload: 65_536,
    });
  }
}

export class Sandbox {
  constructor(private readonly client: Client, readonly key: string) {}

  private get path(): string { return root + "/" + encodeURIComponent(this.key); }

  info(): Promise<SandboxInfo> { return this.client.request(this.path); }
  start(): Promise<void> { return this.client.request(this.path + "/start", "POST"); }
  stop(): Promise<void> { return this.client.request(this.path + "/stop", "POST"); }
  restart(): Promise<void> { return this.client.request(this.path + "/restart", "POST"); }

  async delete(): Promise<void> {
    const { instance } = await this.info();
    if (!instance) throw new SandboxError(409);
    await this.client.request(this.path + "/instances/" + encodeURIComponent(instance), "DELETE");
  }

  exec(command: string, args: string[] = [], options: ExecOptions = {}): Promise<ExecResult> {
    return this.client.request(this.path + "/exec", "POST", { ...options, command, args });
  }

  async readFile(path: string): Promise<Uint8Array> {
    const { data } = await this.client.request<{ data: string }>(this.filePath(path));
    return Buffer.from(data, "base64");
  }

  writeFile(path: string, data: Uint8Array): Promise<void> {
    return this.client.request(this.filePath(path), "PUT", { data: Buffer.from(data).toString("base64") });
  }

  private filePath(path: string): string { return this.path + "/files?" + new URLSearchParams({ path }); }

  pty(size: { cols?: number; rows?: number } = {}): WebSocket {
    return this.client.openPty(this.key, size);
  }
}
