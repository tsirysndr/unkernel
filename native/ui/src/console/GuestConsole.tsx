// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Skeleton } from "../shared/Skeleton";
import { useEffect, useRef, useState } from "react";
import { WTerm } from "@wterm/dom";
import "@wterm/dom/src/terminal.css";
import { request } from "../shared/client";

import { logEvents } from "../shared/events";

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
  const [loaded, setLoaded] = useState(false);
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
    let closed = false,
      stop: (() => void) | undefined;
    void ready
      .current!.then((term) => {
        if (closed) return;
        stop = logEvents({
          id,
          position: () => position.current,
          receive: ({ run, start, bytes }) => {
            if (
              position.current.run !== run ||
              position.current.cursor !== start
            )
              term.write("\x1bc");
            const data = Uint8Array.from(atob(bytes), (c) => c.charCodeAt(0));
            if (data.length) term.write(data);
            setLoaded(true);
            position.current = { run, cursor: start + data.length };
            setError("");
          },
        });
      })
      .catch((e) => {
        if (!closed) setError(e.message);
      });
    return () => {
      closed = true;
      stop?.();
    };
  }, [id, selected]);
  return (
    <div className="console">
      {selected && !loaded && !error && (
        <Skeleton label="Loading console output" layout="console" />
      )}
      {error && <p role="alert">{error}</p>}
      <div className="screen" aria-label="Guest terminal" ref={host} />
    </div>
  );
}
