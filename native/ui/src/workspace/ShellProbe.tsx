// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect } from "react";
import { api } from "./session";

// The worker can accept a WebSocket before the guest can accept a PTY.
export function ShellProbe({ guest, serial, finish }: {
  guest: string; serial: boolean; finish: (guest: string, ready: boolean) => void;
}) {
  useEffect(() => {
    const url = new URL(api + "/guests/" + guest + "/terminal?rows=24&cols=80", location.href);
    url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
    let socket: WebSocket;
    let timeout: number;
    let delay = 1000;
    const deadline = Date.now() + 5 * 60_000;
    function disconnect() {
      clearTimeout(timeout);
      socket.onmessage = socket.onerror = socket.onclose = null;
      socket.close();
    }
    function retry() {
      disconnect();
      if (Date.now() >= deadline) finish(guest, false);
      else {
        timeout = window.setTimeout(connect, delay);
        delay = Math.min(5000, delay * 2);
      }
    }
    function connect() {
      let output = "";
      const decoder = new TextDecoder();
      socket = new WebSocket(url, ["kwtty"]);
      socket.binaryType = "arraybuffer";
      timeout = window.setTimeout(retry, 15_000);
      socket.onclose = socket.onerror = retry;
      socket.onmessage = ({ data }) => {
        if (typeof data === "string") {
          if (data !== "ready") return retry();
        } else {
          if (!data.byteLength) return;
          if (serial) {
            output = (output + decoder.decode(data, { stream: true })).slice(-8192);
            const plain = output.replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, "");
            if (!/(?:^|[\r\n])(?:[^\r\n]*login:|[^\r\n]*@[^\r\n]*[#$])\s*$/m.test(plain)) return;
          }
        }
        disconnect();
        finish(guest, true);
      };
    }
    connect();
    return disconnect;
  }, [guest, serial, finish]);
  return null;
}
