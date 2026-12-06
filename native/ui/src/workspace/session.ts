// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export const workspace = location.pathname.slice(1);
export const api = "/v1/workspaces/" + workspace;
const expired = "Open a new link from ssh ui@ssh.tsiry-sandratraina.com to authorize this browser.";
const lock = "unkernel-workspace:" + workspace;

function encode(bytes: ArrayBuffer) {
  return btoa(String.fromCharCode(...new Uint8Array(bytes))).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
}

async function browserKey(create: boolean): Promise<CryptoKeyPair | undefined> {
  const db = await new Promise<IDBDatabase>((resolve, reject) => {
    const open = indexedDB.open("unkernel-workspace-keys", 1);
    open.onupgradeneeded = () => open.result.createObjectStore("keys");
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  });
  try {
    const saved = await new Promise<CryptoKeyPair | undefined>((resolve, reject) => {
      const read = db.transaction("keys").objectStore("keys").get(workspace);
      read.onsuccess = () => resolve(read.result);
      read.onerror = () => reject(read.error);
    });
    if (saved || !create) return saved;
    const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, ["sign", "verify"]);
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction("keys", "readwrite");
      tx.objectStore("keys").add(pair, workspace);
      tx.oncomplete = () => resolve();
      tx.onabort = () => reject(tx.error);
    });
    return pair;
  } finally {
    db.close();
  }
}

function sessionFetch(path: string, init?: RequestInit) {
  return fetch(api + "/session" + path, { cache: "no-store", ...init });
}

let authentication: Promise<void> | undefined;
export function authenticate() {
  const ticket = new URLSearchParams(location.hash.slice(1)).get("key");
  if (ticket && !authentication) {
    authentication = navigator.locks.request(lock, async () => {
      const pair = await browserKey(true);
      const publicKey = encode(await crypto.subtle.exportKey("raw", pair!.publicKey));
      const response = await sessionFetch("", {
        method: "POST", headers: { Authorization: "Bearer " + ticket, "X-Workspace-Public-Key": publicKey },
      });
      if (!response.ok && !(response.status === 401 && (await sessionFetch("")).ok)) {
        throw new Error(response.status === 401 ? expired : "Could not redeem the dashboard link.");
      }
      history.replaceState(history.state, "", location.pathname);
    }).catch(error => { authentication = undefined; throw error; });
  }
  return authentication;
}

export function refreshSession(minimumTTL = 0) {
  return navigator.locks.request(lock, async () => {
    const status = await sessionFetch("");
    if (status.ok && (await status.json()).expires_in > minimumTTL) return;
    if (!status.ok && status.status !== 401) throw new Error("The gateway is unavailable.");
    const pair = await browserKey(false);
    if (!pair) {
      if (status.ok) return; // Legacy sessions remain usable until their original expiry.
      throw new Error(expired);
    }
    const challenge = await sessionFetch("/challenge", { method: "POST" });
    if (!challenge.ok) throw new Error(challenge.status === 401 ? expired : "Could not renew the dashboard session.");
    const nonce: string = await challenge.json();
    const message = new TextEncoder().encode("unkernel-workspace-refresh:v1:" + workspace + ":" + nonce);
    const signature = await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, pair.privateKey, message);
    const renewed = await sessionFetch("/renew", { method: "POST", headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ nonce, signature: encode(signature) }) });
    if (!renewed.ok) throw new Error(renewed.status === 401 ? expired : "Could not renew the dashboard session.");
  });
}

export async function workspaceFetch(url: string, init?: RequestInit) {
  const options: RequestInit = { cache: "no-store", ...init };
  const result = await fetch(url, options);
  if (result.status !== 401) return result;
  await refreshSession();
  return fetch(url, options);
}
