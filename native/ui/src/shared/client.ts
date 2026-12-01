// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { atom, createStore } from "jotai";
import { QueryClient } from "@tanstack/react-query";

export const store = createStore();
const sessionKey = "unkernel.console.token";

function readToken(): string {
  try {
    return sessionStorage.getItem(sessionKey) ?? "";
  } catch {
    return "";
  }
}

const currentToken = atom(readToken());
export const tokenAtom = atom(
  (get) => get(currentToken),
  (_get, set, token: string) => {
    set(currentToken, token);
    try {
      if (token) sessionStorage.setItem(sessionKey, token);
      else sessionStorage.removeItem(sessionKey);
    } catch {
      // Keep the current page usable when browser storage is disabled.
    }
  },
);
export const queries = new QueryClient({
  defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
});
export function disconnect() {
  store.set(tokenAtom, "");
  queries.clear();
}
export async function request(
  path: string,
  init: RequestInit = {},
  token = store.get(tokenAtom),
) {
  const headers = new Headers(init.headers);
  headers.set("Authorization", "Bearer " + token);
  const response = await fetch("/v1/machines" + path, {
    ...init,
    headers,
    cache: "no-store",
    redirect: "error",
  });
  if (!response.ok) {
    if (response.status === 401 && token === store.get(tokenAtom)) disconnect();
    const body = await response.text();
    let message = body;
    try {
      message = JSON.parse(body).error ?? body;
    } catch {
      /* Axum also returns plain text. */
    }
    throw new Error(
      response.status === 401
        ? "Access denied. Check the token printed by unkernel serve."
        : message || response.statusText,
    );
  }
  return response;
}
export function json(method: string, value: unknown) {
  return {
    method,
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(value),
  };
}
