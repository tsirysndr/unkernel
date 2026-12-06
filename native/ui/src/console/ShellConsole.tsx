// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Skeleton } from "../shared/Skeleton";
import { useEffect, useRef, useState } from "react";
import { WTerm } from "@wterm/dom";
import { store, tokenAtom } from "../shared/client";

export function ShellConsole({
  id,
  endpoint,
}: {
  id: string;
  endpoint?: string;
}) {
  const shellLabel = endpoint ? "Sandbox shell" : "Guest shell";
  const host = useRef<HTMLDivElement>(null);
  const [attempt, setAttempt] = useState(0);
  const [loaded, setLoaded] = useState(false);
  const [message, setMessage] = useState("");
  useEffect(() => {
    let socket: WebSocket | undefined;
    let closed = false;
    setMessage("");
    setLoaded(false);
    function send(bytes: Uint8Array) {
      if (socket?.readyState !== WebSocket.OPEN) return;
      for (let start = 0; start < bytes.length; start += 65536)
        socket.send(bytes.slice(start, start + 65536));
    }
    const term = new WTerm(host.current!, {
      autoResize: true,
      webmcp: false,
      onData: (text) => send(new TextEncoder().encode(text)),
      onBinary: send,
      onResize: (cols, rows) => {
        if (socket?.readyState === WebSocket.OPEN && cols && rows)
          socket.send(JSON.stringify({ cols, rows }));
      },
    });
    async function open() {
      await term.init();
      if (closed) return;
      const url = new URL(
        endpoint ?? `/v1/machines/${id}/terminals`,
        location.href,
      );
      url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
      url.search = new URLSearchParams({
        cols: String(term.cols),
        rows: String(term.rows),
      }).toString();
      const bearer = btoa(store.get(tokenAtom))
        .replaceAll("+", "-")
        .replaceAll("/", "_")
        .replace(/=+$/, "");
      socket = new WebSocket(
        url,
        endpoint ? ["kwtty"] : ["kwtty", "bearer." + bearer],
      );
      socket.binaryType = "arraybuffer";
      socket.onmessage = (event) => {
        if (closed) return;
        setLoaded(true);
        if (typeof event.data === "string")
          setMessage(event.data === "ready" ? "" : event.data);
        else term.write(new Uint8Array(event.data));
      };
      socket.onerror = () => {
        if (!closed) setMessage(`Could not connect to the ${shellLabel.toLowerCase()}.`);
      };
      socket.onclose = () => {
        if (!closed) setMessage((previous) => previous || "Shell exited.");
      };
    }
    void open().catch((e) => {
      if (!closed) setMessage(e.message);
    });
    return () => {
      closed = true;
      socket?.close();
      term.destroy();
    };
  }, [id, endpoint, attempt, shellLabel]);
  return (
    <div className="console" aria-busy={!loaded && !message}>
      {!endpoint && !loaded && !message && (
        <Skeleton label={`Opening ${shellLabel.toLowerCase()}`} layout="console" />
      )}
      {message && (
        <p role="status">
          {message}{" "}
          <button onClick={() => setAttempt((n) => n + 1)}>Open shell</button>
        </p>
      )}
      <div className="screen" aria-label={shellLabel} ref={host} />
    </div>
  );
}
