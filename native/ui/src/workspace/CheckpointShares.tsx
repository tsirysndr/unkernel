// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useId, useEffect, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

type Share = { token: string; url: string; guest: string; ready: boolean };
const tokenPattern = /^[a-f0-9]{64}$/;
const lastWorkspaceKey = "unkernel-last-workspace";

export function rememberWorkspace() {
  try { localStorage.setItem(lastWorkspaceKey, location.pathname); } catch { /* Storage can be disabled. */ }
}

function lastWorkspace() {
  try {
    const path = localStorage.getItem(lastWorkspaceKey) ?? "";
    return /^\/[a-f0-9]{32}$/.test(path) ? path : undefined;
  } catch { return undefined; }
}

export function incomingForkLink() {
  const token = new URLSearchParams(location.hash.slice(1)).get("fork");
  if (token && tokenPattern.test(token)) return location.origin + "/share#fork=" + token;
}

function parseLink(text: string) {
  try {
    const url = new URL(text.trim());
    const token = new URLSearchParams(url.hash.slice(1)).get("fork");
    if (url.origin === location.origin && url.pathname === "/share" && token && tokenPattern.test(token)) return token;
  } catch {
    return undefined;
  }
}

export function SharedCheckpointPage() {
  const [message, setMessage] = useState("");
  const token = parseLink(location.href);
  const previous = lastWorkspace();
  async function copyLink() {
    try {
      await navigator.clipboard.writeText(location.href);
      setMessage("Link copied.");
    } catch {
      setMessage("Copy the link from the address bar.");
    }
  }
  return <main className="guest-workspace ws-share-page">
    <a className="ws-brand" href="/"><img src="/ui/logo.svg" alt="" />unkernel <span className="ws-brand-suffix">ssh</span></a>
    <section className="ws-guide"><div>
      <h1>Fork a shared sandbox</h1>
      {token ? <>
        <p>Open your SSH workspace, choose Share &amp; fork, and paste this link to create a writable copy.</p>
        <p>Run <code>ssh ui@{location.hostname}</code> to open your workspace with your SSH key.</p>
        <div className="ws-actions">
          {previous && <a href={previous + "#fork=" + token}>Open last workspace</a>}
          <button onClick={() => void copyLink()}>Copy fork link</button>
        </div>
        <p role="status">{message}</p>
      </> : <p>This fork link is incomplete. Ask the publisher for the full link.</p>}
    </div></section>
  </main>;
}

export function CheckpointShares({ source, initialLink, request, close, imported }: {
  source?: { path: string; name: string };
  initialLink?: string;
  request: (path: string, init?: RequestInit) => Promise<Response>;
  close: () => void;
  imported: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const title = useId();
  const client = useQueryClient();
  const sharesKey = ["workspace-checkpoint-shares", location.pathname];
  const [reviewed, setReviewed] = useState(false);
  const [link, setLink] = useState(initialLink ?? "");
  const [message, setMessage] = useState("");
  const shares = useQuery<Share[]>({ queryKey: sharesKey, queryFn: async () => (await request("/shares")).json() });
  const change = useMutation({
    mutationFn: async ({ path, init }: { path: string; init: RequestInit; success: string }) => {
      await request(path, init);
    },
    onSuccess: async (_, operation) => {
      setMessage(operation.success);
      if (operation.path === "/shares/fork") {
        imported();
        setLink("");
      }
    },
    onSettled: () => client.invalidateQueries({ queryKey: sharesKey }),
  });
  function update(path: string, init: RequestInit, success: string) {
    setMessage("");
    change.mutate({ path, init, success });
  }
  useEffect(() => { dialog.current?.showModal(); }, []);
  const token = parseLink(link);
  return <dialog ref={dialog} className="ws-picker ws-delete ws-share-dialog" aria-labelledby={title}
    onCancel={event => { event.preventDefault(); if (!change.isPending) close(); }}>
    <h2 id={title}>{source ? "Publish a checkpoint" : "Share & fork"}</h2>
    {source ? <>
      <p>Anyone with the link can fork the stopped disk from <strong>{source.name}</strong>. Each copy starts with a fresh boot and its own Unkernel network identity.</p>
      <label className="ws-share-review"><input type="checkbox" checked={reviewed} onChange={event => setReviewed(event.target.checked)} />
        I reviewed the disk, including hidden files, for credentials and private data.</label>
      <div className="ws-actions"><button disabled={!reviewed || change.isPending}
        onClick={() => update(source.path, { method: "POST" }, "Checkpoint published. Copy its fork link below.")}>Publish checkpoint</button></div>
    </> : <form onSubmit={event => {
      event.preventDefault();
      if (token) update("/shares/fork", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ token }) }, "Sandbox forked. Start it from the sandbox list.");
    }}>
      <label>Fork link<input type="url" className="ws-share-link" placeholder={location.origin + "/share"} value={link} onChange={event => setLink(event.target.value)} /></label>
      <div className="ws-actions"><button disabled={!token || change.isPending}>Fork sandbox</button></div>
    </form>}
    {!!shares.data?.length && <section aria-label="Published checkpoints">
      <h3>Your checkpoints</h3>
      <ul>{shares.data.map(share => <li key={share.token}>
        <strong>{share.guest}</strong>
        <div className="ws-actions">
          {share.ready && <button onClick={async () => {
            try {
              await navigator.clipboard.writeText(share.url);
              setMessage("Link copied.");
            } catch {
              setMessage(share.url);
            }
          }}>Copy fork link</button>}
          <button disabled={change.isPending} onClick={() => update("/shares", { method: "DELETE", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ token: share.token }) }, "Link revoked. Existing forks keep their disks.")}>
            {share.ready ? "Revoke link" : "Remove unpublished checkpoint"}
          </button>
        </div>
      </li>)}</ul>
    </section>}
    {change.isPending && <p role="status">Saving checkpoint changes…</p>}
    {message && <p role="status">{message}</p>}
    {(change.error || shares.error) && <p className="ws-error" role="alert">{(change.error ?? shares.error)?.message}</p>}
    <div className="ws-actions"><button disabled={change.isPending} onClick={close}>Close</button></div>
  </dialog>;
}
