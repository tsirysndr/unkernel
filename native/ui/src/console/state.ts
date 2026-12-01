// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { atom } from "jotai";

type ConsoleTab = { key: number; machine: number | null };
export type Pane = {
  selected: number;
  tabs: ConsoleTab[];
  hidden?: boolean;
  size: "normal" | "collapsed" | "expanded";
};
export const paneAtom = atom<Pane | null>(null);

export function addTab(pane: Pane | null, machine: number | null): Pane {
  const tabs = pane?.tabs ?? [];
  const key = (tabs.at(-1)?.key ?? 0) + 1;
  return {
    selected: key,
    tabs: [...tabs, { key, machine }],
    size: pane?.size === "expanded" ? "expanded" : "normal",
  };
}

export const openConsoleAtom = atom(null, (get, set, id: number) => {
  const pane = get(paneAtom);
  const current =
    pane?.tabs.find((t) => t.key === pane.selected && t.machine === id) ??
    pane?.tabs.find((t) => t.machine === id);
  if (pane && current) {
    set(paneAtom, {
      ...pane,
      selected: current.key,
      hidden: false,
      size: pane.size === "expanded" ? "expanded" : "normal",
    });
  } else set(paneAtom, addTab(pane, id));
});

export function retainTabs(pane: Pane, tabs: ConsoleTab[]): Pane | null {
  if (!tabs.length) return null;
  const selected = tabs.some((t) => t.key === pane.selected)
    ? pane.selected
    : tabs[tabs.length - 1].key;
  return { ...pane, tabs, selected };
}
