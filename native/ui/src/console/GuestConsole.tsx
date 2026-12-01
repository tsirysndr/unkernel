// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { WTerm } from "@wterm/dom";
import "@wterm/dom/src/terminal.css";
import { request } from "../shared/client";

export function GuestConsole({
  id,
  active,
  selected,
}: {
  id: string;
  active: boolean;
  selected: boolean;
}) {
  const host = useRef<HTMLDivElement>(null);
  const enabled = useRef(active);
  enabled.current = active;
  const [error, setError] = useState("");
  const ready = useRef<Promise<WTerm> | null>(null);
  const position = useRef({ cursor: 0, run: "" });
  useEffect(() => {
    const controller = new AbortController();
    const { signal } = controller;
    let writing = Promise.resolve();
    const send = (input: string | Uint8Array) => {
      if (!enabled.current || signal.aborted) return;
      const data =
        typeof input === "string" ? new TextEncoder().encode(input) : input;
      writing = writing
        .then(async () => {
          for (let i = 0; i < data.length; i += 65536) {
            await request(`/${id}/stdin`, {
              method: "POST",
              body: data.slice(i, i + 65536),
              signal,
            });
          }
        })
        .catch((e) => {
          if (!signal.aborted) setError(e.message);
        });
    };
    const term = new WTerm(host.current!, {
      autoResize: true,
      webmcp: false,
      onData: send,
      onBinary: send,
    });
    ready.current = term.init().then(() => term);
    return () => {
      controller.abort();
      term.destroy();
    };
  }, [id]);

  useEffect(() => {
    if (!selected) return;
    const controller = new AbortController();
    const { signal } = controller;
    let timer: ReturnType<typeof setTimeout>;
    const follow = async () => {
      try {
        const term = await ready.current!;
        while (!signal.aborted) {
          const { cursor, run } = position.current;
          const response = await request(
            `/${id}/logs?follow=true&offset=${cursor}&run=${run}`,
            { signal },
          );
          const bytes = new Uint8Array(await response.arrayBuffer());
          if (signal.aborted) return;
          const nextRun = response.headers.get("x-log-run")!;
          const start = Number(response.headers.get("x-log-offset"));
          if (nextRun !== run || start !== cursor) term.write("\x1bc");
          if (bytes.length) term.write(bytes);
          position.current = { run: nextRun, cursor: start + bytes.length };
          setError("");
        }
      } catch (e) {
        if (!signal.aborted) {
          setError((e as Error).message);
          timer = setTimeout(follow, 1000);
        }
      }
    };
    void follow();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [id, selected]);
  return (
    <div className="console">
      {error && <p role="alert">{error}</p>}
      <div className="screen" aria-label="Guest terminal" ref={host} />
    </div>
  );
}
