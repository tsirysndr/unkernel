// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { createContext } from "react";
import type { Branch } from "./branch.ts";

export const RestartFromSnapshot = createContext<((link: string, state: Branch) => Promise<void>) | null>(null);
const store = "snapshots";

async function transaction<T>(mode: IDBTransactionMode, task: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
        const request = indexedDB.open("kw.try.snapshots", 1);
        request.onupgradeneeded = () => request.result.createObjectStore(store);
        request.onsuccess = () => resolve(request.result);
        request.onerror = () => reject(request.error);
    });
    try {
        return await new Promise<T>((resolve, reject) => {
            const tx = db.transaction(store, mode);
            const request = task(tx.objectStore(store));
            tx.oncomplete = () => resolve(request.result);
            tx.onabort = () => reject(tx.error || new Error("Snapshot storage was interrupted"));
        });
    } finally {
        db.close();
    }
}

export const snapshotDate = (link: string): Promise<number | undefined> =>
    transaction("readonly", (s) => s.get(link + ".time"));
export const loadSnapshot = (link: string): Promise<Branch | undefined> => transaction("readonly", (s) => s.get(link));
export const saveSnapshot = (link: string, state: Branch) =>
    transaction("readwrite", (s) => {
        s.put(state, link);
        return s.put(Date.now(), link + ".time");
    });
export const removeSnapshot = (link: string) =>
    transaction("readwrite", (s) => {
        s.delete(link);
        return s.delete(link + ".time");
    });

export const slotKey = (link: string) => "kw.try.disk-slot." + link;
export function activeSlot(link: string): string {
    try {
        const value = localStorage.getItem(slotKey(link));
        return value === "a" || value === "b" ? "-" + value : "";
    } catch {
        return "";
    }
}
let pending: { link: string; slot: "a" | "b" } | undefined;
export function beginSlot(link: string, slot: "a" | "b") {
    pending = { link, slot };
}
export function bootSlot(link: string) {
    return pending?.link === link ? "-" + pending.slot : activeSlot(link);
}
export function commitSlot(link: string) {
    if (pending?.link !== link) return;
    localStorage.setItem(slotKey(link), pending.slot);
    pending = undefined;
}
