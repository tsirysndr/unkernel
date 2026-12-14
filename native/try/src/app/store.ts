// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Pooya Parsa <pooya@pi0.io>
// A small external store: a value read with get(), replaced field by field
// with set(), watched with subscribe(); React binds it with
// useSyncExternalStore. Copied from web/src/core/store.ts (createStore()
// only): the page does not import from web/.
import { useSyncExternalStore } from "react";

export type Listener = () => void;

export interface Store<T extends object> {
    /** The current value. The same reference until the next change. */
    get(): T;
    /** Replace the fields `patch` gives (or returns, from the current value), then notify. */
    set(patch: Partial<T> | ((value: T) => Partial<T>)): void;
    /** Call `listener` after each change; returns the unsubscribe. */
    subscribe(listener: Listener): () => void;
}

export function createStore<T extends object>(init: T): Store<T> {
    let value = init;
    const listeners = new Set<Listener>();
    return {
        get: () => value,
        set(patch) {
            value = { ...value, ...(typeof patch === "function" ? patch(value) : patch) };
            for (const l of listeners) l();
        },
        subscribe(listener) {
            listeners.add(listener);
            return () => {
                listeners.delete(listener);
            };
        },
    };
}

/** A field of a store; the component re-renders when it changes. */
export function useStoreValue<T extends object, U>(store: Store<T>, select: (v: T) => U): U {
    return useSyncExternalStore(store.subscribe, () => select(store.get()));
}
