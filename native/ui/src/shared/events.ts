// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { disconnect, queries, store, tokenAtom } from "./client";

// Fetch allows a bearer header and keeps the credential out of URLs.
export function streamEvents(
  url: () => string,
  token: string,
  receive: (type: string, data: string) => void,
  denied: () => void,
  connection?: (live: boolean) => void,
) {
  const control = new AbortController();
  const { signal } = control;
  let timer = 0;
  async function open() {
    try {
      const response = await fetch(url(), {
        signal,
        redirect: "error",
        cache: "no-store",
        headers: {
          Authorization: "Bearer " + token,
          Accept: "text/event-stream",
        },
      });
      if (signal.aborted) return;
      if (response.status === 401) {
        denied();
        return;
      }
      if (
        !response.ok ||
        !response.body ||
        !response.headers.get("content-type")?.startsWith("text/event-stream")
      ) {
        throw new Error("Event stream unavailable");
      }
      connection?.(true);
      const reader = response.body
        .pipeThrough(new TextDecoderStream())
        .getReader();
      let buffer = "";
      try {
        while (!signal.aborted) {
          const { done, value } = await reader.read();
          if (done || signal.aborted) break;
          buffer += value;
          let end;
          while ((end = /\r?\n\r?\n/.exec(buffer))) {
            const block = buffer.slice(0, end.index).split(/\r?\n/);
            buffer = buffer.slice(end.index + end[0].length);
            const type = block
              .find((line) => line.startsWith("event:"))
              ?.slice(6)
              .trim();
            if (type) {
              receive(
                type,
                block
                  .filter((line) => line.startsWith("data:"))
                  .map((line) => line.slice(5).replace(/^ /, ""))
                  .join("\n"),
              );
            }
          }
        }
      } finally {
        await reader.cancel();
      }
    } catch {
      /* Reopen with the last delivered log cursor. */
    }
    if (!signal.aborted) {
      connection?.(false);
      timer = window.setTimeout(open, 1200);
    }
  }
  void open();
  return () => {
    control.abort();
    clearTimeout(timer);
  };
}

type Position = { cursor: number; run: string };
type Log = { run: string; start: number; bytes: string };
type Monitor = { error?: string; lines?: string[]; time: number };
let auth = "",
  stop: (() => void) | undefined;
let log:
  | { id: string; position: () => Position; receive: (data: Log) => void }
  | undefined;
type MonitorSubscription = { id: string; receive: (data: Monitor) => void };
const monitors = new Set<MonitorSubscription>();
const monitorId = () => Array.from(monitors).at(-1)?.id;
function refresh() {
  stop?.();
  if (!auth) return;
  const token = auth;
  stop = streamEvents(
    () => {
      const params = new URLSearchParams();
      if (log) {
        const pos = log.position();
        params.set("logs", log.id);
        params.set("offset", String(pos.cursor));
        if (pos.run) params.set("run", pos.run);
      }
      const id = monitorId();
      if (id) params.set("monitor", id);
      return "/v1/events?" + params;
    },
    token,
    (type, raw) => {
      const data = JSON.parse(raw);
      if (type === "machines") queries.setQueryData(["machines"], data);
      if (type === "logs") log?.receive(data);
      if (type === "monitor") {
        const id = monitorId();
        for (const listener of [...monitors]) {
          if (listener.id === id) {
            listener.receive(data);
          }
        }
      }
    },
    () => {
      if (store.get(tokenAtom) === token) disconnect();
    },
  );
}
export function inventoryEvents(token: string) {
  auth = token;
  refresh();
  return () => {
    auth = "";
    stop?.();
  };
}
export function logEvents(subscription: NonNullable<typeof log>) {
  log = subscription;
  refresh();
  return () => {
    if (log === subscription) {
      log = undefined;
      refresh();
    }
  };
}
export function monitorEvents(subscription: MonitorSubscription) {
  const old = monitorId();
  monitors.add(subscription);
  if (old !== monitorId()) refresh();
  return () => {
    const old = monitorId();
    monitors.delete(subscription);
    if (old !== monitorId()) refresh();
  };
}

// Prime one reading when the user inspects a machine. Stop immediately after
// the first sample unless the modal is open and still consuming the feed.
export function primeMonitor(id: string) {
  const stop = monitorEvents({
    id,
    receive: (data) => {
      if (data.lines) done();
    },
  });
  const timer = window.setTimeout(done, 30000);
  function done() {
    clearTimeout(timer);
    stop();
  }
  return done;
}
