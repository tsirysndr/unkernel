// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { atom } from "jotai";
export type Pane = {
  id: number | null;
  tabs: number[];
  hidden?: boolean;
  size: "normal" | "collapsed" | "expanded";
};
export const paneAtom = atom<Pane | null>(null);

export const openConsoleAtom = atom(null, (get, set, id: number) => {
  const pane = get(paneAtom);
  const tabs = pane?.tabs ?? [];
  set(paneAtom, {
    id,
    tabs: tabs.includes(id) ? tabs : [...tabs, id],
    size: pane?.size === "expanded" ? "expanded" : "normal",
  });
});

export function retainTabs(pane: Pane, tabs: number[]): Pane | null {
  if (!tabs.length) return null;
  const id =
    pane.id !== null && tabs.includes(pane.id) ? pane.id : tabs.at(-1)!;
  return { ...pane, tabs, id };
}
