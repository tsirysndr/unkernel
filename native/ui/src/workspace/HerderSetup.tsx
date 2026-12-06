// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { workspaceFetch } from "./session";
import { IconX } from "@tabler/icons-react";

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
    const controller = new AbortController();
    async function enroll() {
      const response = await workspaceFetch(endpoint, { method: "POST", cache: "no-store", signal: controller.signal });
      if (!response.ok) throw new Error(response.status === 401 ? "Workspace expired. Sign in again via SSH." : "Could not start Herder setup (" + response.status + ").");
      const { error, address, enrollment } = await response.json();
      if (controller.signal.aborted) return;
      if (error) return setReply({ error });
      const listeners: string[] = address.addresses;
      const listener = listeners.find(s => /^127\.0\.0\.1:\d+$/.test(s)) ?? listeners.find(s => /^[\d.]+:\d+$/.test(s));
      const port = Number(listener?.split(":").pop());
      if (!port || port > 65535) return setReply({ error: "Herder needs a listener reachable on sandbox loopback." });
      if (enrollment.type === "error" && enrollment.message.includes("owner already")) return setReply({ owned: true, port });
      if (enrollment.type !== "own" || !/^[a-f0-9]{64}$/.test(enrollment.fingerprint) || !/^[a-z0-9]{3}-[a-z0-9]{3}$/i.test(enrollment.code))
        return setReply({ error: "Herder could not open first-owner enrollment." });
      setReply({ port, fingerprint: enrollment.fingerprint, code: enrollment.code, expires: enrollment.expires_at });
    }
    void enroll().catch(e => { if (!controller.signal.aborted) setReply({ error: e.message }); });
    return () => controller.abort();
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
    {!reply && <p role="status">Connecting to Herder in your sandbox…</p>}
    {reply?.error ? <><p role="alert">{reply.error}</p><button onClick={() => setAttempt(n => n + 1)}>Retry</button></> : reply && <>
      <label>Local port <input value={local} inputMode="numeric" onChange={e => { setLocal(e.target.value); setCopied(false); }} /></label>
      {valid ? <><p>Run this tunnel on the device where you use Herder. Keep it open while connected.</p>
        <pre>{`ssh -NT -o ExitOnForwardFailure=yes -L 127.0.0.1:${port}:127.0.0.1:${reply.port} ${os}@${location.hostname}`}</pre></> : <p>Choose a port between 1 and 65535.</p>}
      {expired && <button onClick={() => setAttempt(n => n + 1)}>Renew expired link</button>}
      {reply.owned ? <p>This sandbox already has a Herder owner. Reconnect with your paired device.</p> : link && <>
        <p>Open the private link and approve the matching code <strong>{reply.code}</strong>.</p>
        <a href={link}>Open in Herder</a> <button onClick={async () => { try { await navigator.clipboard.writeText(link); setCopied(true); } catch { setCopied(false); } }}>{copied ? "Copied" : "Copy enrollment link"}</button>
      </>}
    </>}
  </dialog>;
}
