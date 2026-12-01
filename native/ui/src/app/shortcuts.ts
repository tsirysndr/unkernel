// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect } from "react";

export function useShortcuts(keys: Record<string, () => void>) {
  useEffect(() => {
    function press(e: KeyboardEvent) {
      if (
        e.defaultPrevented ||
        e.repeat ||
        e.isComposing ||
        e.metaKey ||
        e.ctrlKey ||
        document.querySelector("dialog[open]")
      )
        return;
      if (
        e.target instanceof Element &&
        e.target.closest(
          "input,textarea,select,[contenteditable=true],.wterm,.screen",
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
