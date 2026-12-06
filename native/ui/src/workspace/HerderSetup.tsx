// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { IconX } from "@tabler/icons-react";
import setup from "./herder-setup.sh?raw";

type Reply = { error?: string; owned?: boolean; fingerprint?: string; code?: string; expires?: string; port?: number };
export function HerderSetup({ os, endpoint, close }: { os: string; endpoint: string; close: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [reply, setReply] = useState<Reply>();
  const [attempt, setAttempt] = useState(0);
  const [local, setLocal] = useState("7447");
  const [expired, setExpired] = useState(false);
  const [copied, setCopied] = useState(false);
  useEffect(() => { dialog.current?.showModal(); }, []);
  useEffect(() => {
    setReply(undefined);
    setExpired(false);
    setCopied(false);
    const url = new URL(endpoint, location.href);
    url.protocol = location.protocol === "https:" ? "wss:" : "ws:";
    url.search = "rows=24&cols=120";
    const socket = new WebSocket(url, "kwtty");
    socket.binaryType = "arraybuffer";
    let finished = false;
    let phase = 0;
    let buffer = "";
    const finish = (value: Reply) => {
      if (finished) return;
      finished = true;
      setReply(value);
      socket.close();
    };
    const timeout = window.setTimeout(() => finish({ error: "Setup timed out. Check that the guest is running, then retry." }), 180000);
    const send = (s: string) => socket.send(new TextEncoder().encode(s));
    socket.onmessage = event => {
      if (finished || typeof event.data === "string") return;
      buffer = (buffer + new TextDecoder().decode(event.data)).slice(-32768);
      if (phase === 0) {
        phase++;
        send("stty -echo; printf '\\036HERDER_READY\\n'; exec /bin/sh -s\n");
      } else if (phase === 1 && buffer.includes("\x1eHERDER_READY")) {
        phase++;
        const lines = btoa(String.fromCharCode(...new TextEncoder().encode(setup))).match(/.{1,256}/g)!.join("\n");
        send("/run/kw-lower/bin/busybox base64 -d <<'HERDER_SCRIPT' | /bin/sh\n" + lines + "\nHERDER_SCRIPT\nexit\n");
      } else {
        const result = /\x1eHERDER_RESULT ([^\r\n]+)[\r\n]/.exec(buffer);
        if (result) {
          try {
            const { error, address, enrollment } = JSON.parse(result[1]);
            if (error) return finish({ error });
            const listeners: string[] = address.addresses;
            const listener = listeners.find(s => /^127\.0\.0\.1:\d+$/.test(s)) ?? listeners.find(s => /^[\d.]+:\d+$/.test(s));
            const port = Number(listener?.split(":").pop());
            if (!port || port > 65535) return finish({ error: "Herder needs a listener reachable on guest loopback." });
            if (enrollment.type === "error" && enrollment.message.includes("owner already")) return finish({ owned: true, port });
            if (enrollment.type !== "own" || !/^[a-f0-9]{64}$/.test(enrollment.fingerprint) || !/^[a-z0-9]{3}-[a-z0-9]{3}$/i.test(enrollment.code))
              return finish({ error: "Herder could not open first-owner enrollment." });
            finish({ port, fingerprint: enrollment.fingerprint, code: enrollment.code, expires: enrollment.expires_at });
          }
          catch { finish({ error: "The guest returned an invalid enrollment response." }); }
        }
      }
    };
    socket.onclose = socket.onerror = () => finish({ error: "Herder setup disconnected. Check the guest terminal and retry." });
    return () => { finished = true; clearTimeout(timeout); socket.close(); };
  }, [endpoint, attempt]);
  useEffect(() => {
    if (!reply?.expires) return;
    const timer = setTimeout(() => setExpired(true), Math.max(0, Date.parse(reply.expires) - Date.now()));
    return () => clearTimeout(timer);
  }, [reply]);
  const port = Number(local);
  const valid = /^\d+$/.test(local) && port > 0 && port <= 65535;
  const link = reply?.fingerprint && reply.code && valid && !expired
    ? "herder://own?" + new URLSearchParams({ host: "127.0.0.1:" + port, fp: reply.fingerprint, code: reply.code, name: os }) : "";
  return <dialog ref={dialog} className="ws-picker ws-herder" onCancel={close} aria-labelledby="herder-title">
    <header><h2 id="herder-title">Set up Herder · {os}</h2><button aria-label="Close Herder setup" onClick={close}><IconX /></button></header>
    {!reply && <p role="status">Connecting to Herder in your guest…</p>}
    {reply?.error ? <><p role="alert">{reply.error}</p><button onClick={() => setAttempt(n => n + 1)}>Retry</button></> : reply && <>
      <label>Local port <input value={local} inputMode="numeric" onChange={e => { setLocal(e.target.value); setCopied(false); }} /></label>
      {valid ? <><p>Run this tunnel on the device where you use Herder. Keep it open while connected.</p>
        <pre>{`ssh -NT -o ExitOnForwardFailure=yes -L 127.0.0.1:${port}:127.0.0.1:${reply.port} ${os}@${location.hostname}`}</pre></> : <p>Choose a port between 1 and 65535.</p>}
      {expired && <button onClick={() => setAttempt(n => n + 1)}>Renew expired link</button>}
      {reply.owned ? <p>This guest already has a Herder owner. Reconnect with your paired device.</p> : link && <>
        <p>Open the private link and approve the matching code <strong>{reply.code}</strong>.</p>
        <a href={link}>Open in Herder</a> <button onClick={async () => { try { await navigator.clipboard.writeText(link); setCopied(true); } catch { setCopied(false); } }}>{copied ? "Copied" : "Copy enrollment link"}</button>
      </>}
    </>}
  </dialog>;
}
