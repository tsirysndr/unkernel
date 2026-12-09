// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { IconCheck, IconCopy, IconPlus, IconTrash } from "@tabler/icons-react";
import { Skeleton } from "../shared/Skeleton";
import { workspace } from "./session";

type ApiKey = { id: string; name: string; created_at: number };
type Request = (path: string, init?: RequestInit) => Promise<Response>;

export function ApiKeys({ request }: { request: Request }) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [token, setToken] = useState("");
  const [copyState, setCopyState] = useState<"idle" | "copied" | "failed">("idle");
  const [target, setTarget] = useState<ApiKey | null>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const queryKey = ["workspace-api-keys", workspace];
  const keys = useQuery({
    queryKey,
    queryFn: async (): Promise<ApiKey[]> => (await request("/api-keys")).json(),
  });
  const create = useMutation({
    mutationFn: async (label: string) => {
      const response = await request("/api-keys", {
        method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ name: label }),
      });
      const { token }: { token: string } = await response.json();
      setToken(token);
    },
    onSuccess: () => {
      setCopyState("idle");
      setName("");
      void client.invalidateQueries({ queryKey });
    },
  });
  const revoke = useMutation({
    mutationFn: async (key: ApiKey) => { await request("/api-keys/" + key.id, { method: "DELETE" }); },
    onSuccess: () => {
      setTarget(null);
      void client.invalidateQueries({ queryKey });
    },
  });
  useEffect(() => {
    if (target) dialog.current?.showModal();
  }, [target]);

  return <>
    <section className="ws-guide ws-identity">
      <div>
        <p>Use an API key to create and control sandboxes owned by this SSH fingerprint.</p>
        <form className="ws-sdk-key-form" onSubmit={event => {
          event.preventDefault();
          if (name.trim()) create.mutate(name.trim());
        }}>
          <label htmlFor="sdk-key-name">Key name</label>
          <div className="ws-actions">
            <input id="sdk-key-name" value={name} maxLength={80} placeholder="Local development"
              onChange={event => setName(event.currentTarget.value)} required />
            <button disabled={!name.trim() || create.isPending}>
              <IconPlus size={15} /> {create.isPending ? "Generating…" : "Generate API key"}
            </button>
          </div>
        </form>
        {create.error && <p role="alert" className="ws-error">{create.error.message}</p>}
        {token && <div>
          <p role="status">Copy this key now. It’s shown once.</p>
          <div className="ws-command">
            <code>{token}</code>
            <button aria-label="Copy API key" onClick={async () => {
              try { await navigator.clipboard.writeText(token); setCopyState("copied"); }
              catch { setCopyState("failed"); }
            }}>{copyState === "copied" ? <IconCheck /> : <IconCopy />}</button>
          </div>
          {copyState === "failed" && <p role="status">Clipboard unavailable. Select and copy the key.</p>}
          {copyState === "copied" && <p role="status">API key copied.</p>}
          <div className="ws-actions"><button onClick={() => setToken("")}>Hide key</button></div>
        </div>}
      </div>
    </section>
    {keys.error && <p role="alert" className="ws-error">{keys.error.message}</p>}
    <div className="ws-scroll">
      <table className="ws-table">
        <thead><tr><th>Name</th><th>Created</th><th>Actions</th></tr></thead>
        <tbody>
          {keys.isPending && <tr><td colSpan={3}><Skeleton label="Loading API keys" /></td></tr>}
          {keys.data?.length === 0 && <tr><td colSpan={3}>No API keys yet.</td></tr>}
          {keys.data?.map(key => <tr key={key.id}>
            <td>{key.name}</td>
            <td>{new Date(key.created_at * 1000).toLocaleString()}</td>
            <td><div className="ws-actions"><button aria-label={"Revoke " + key.name} onClick={() => {
              revoke.reset(); setTarget(key);
            }}><IconTrash size={16} /> Revoke</button></div></td>
          </tr>)}
        </tbody>
      </table>
    </div>
    {target && <dialog ref={dialog} className="ws-picker ws-delete" aria-labelledby="sdk-key-confirm-title"
      onCancel={event => { event.preventDefault(); if (!revoke.isPending) setTarget(null); }}>
      <h2 id="sdk-key-confirm-title">Revoke {target.name}?</h2>
      <p>Clients using this key will lose access to your sandboxes.</p>
      {revoke.error && <p role="alert" className="ws-error">{revoke.error.message}</p>}
      <div className="ws-actions">
        <button autoFocus disabled={revoke.isPending} onClick={() => setTarget(null)}>Cancel</button>
        <button className="ws-destructive" disabled={revoke.isPending} onClick={() => revoke.mutate(target)}>
          {revoke.isPending ? "Revoking…" : "Revoke API key"}
        </button>
      </div>
    </dialog>}
  </>;
}
