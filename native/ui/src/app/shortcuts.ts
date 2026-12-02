// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect } from "react";

export const machineShortcuts = {
  start: ["S", "Start"],
  stop: ["X", "Stop"],
  restart: ["R", "Restart"],
  monitor: ["M", "Monitor"],
  checkpoint: ["K", "Checkpoint"],
  pause: ["P", "Pause or resume"],
  branch: ["B", "Branch"],
  console: ["C", "Open console"],
} as const;

export type MachineAction = keyof typeof machineShortcuts;

const browser = navigator as Navigator & {
  userAgentData?: { platform?: string };
};
const macKeyboard = /^mac/i.test(
  browser.userAgentData?.platform || browser.platform,
);

// Keep DOM key names for event handling and aria-keyshortcuts.
export function displayShortcut(shortcut: string) {
  return macKeyboard ? shortcut.replace(/^Alt\+/, "⌥") : shortcut;
}

export function shortcutLabel(action: MachineAction) {
  return "Alt+" + machineShortcuts[action][0];
}

export function useShortcuts(keys: Record<string, () => void>) {
  useEffect(() => {
    function press(e: KeyboardEvent) {
      if (
        e.defaultPrevented ||
        e.repeat ||
        e.isComposing ||
        e.metaKey ||
        e.ctrlKey ||
        (e.altKey && e.shiftKey) ||
        document.querySelector("dialog[open]")
      )
        return;
      if (
        e.target instanceof Element &&
        e.target.closest(
          "input,textarea,select,[contenteditable]:not([contenteditable=false]),.wterm,.screen",
        )
      )
        return;
      const key = e.altKey ? "Alt+" + e.code : e.key;
      if (Object.hasOwn(keys, key)) {
        e.preventDefault();
        keys[key]();
      }
    }
    window.addEventListener("keydown", press);
    return () => window.removeEventListener("keydown", press);
  }, [keys]);
}
