// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useState } from "react";
import { useRouterState } from "@tanstack/react-router";
import { Cable, Monitor } from "lucide-react";

export function StatusLine({ connected }: { connected: boolean }) {
  const [mode, setMode] = useState("NORMAL");
  const path = useRouterState({ select: (s) => s.location.pathname });
  useEffect(() => {
    const update = () => {
      const el = document.activeElement;
      setMode(
        el?.closest(".console")
          ? "TERMINAL"
          : el?.matches("input,textarea,select")
            ? "INSERT"
            : "NORMAL",
      );
    };
    const blur = () => queueMicrotask(update);
    document.addEventListener("focusin", update);
    document.addEventListener("focusout", blur);
    update();
    return () => {
      document.removeEventListener("focusin", update);
      document.removeEventListener("focusout", blur);
    };
  }, []);
  return (
    <footer className="statusline" aria-label="Workspace status">
      <b className="mode">{mode}</b>
      <span className="statuspath">
        {!connected ? "host/access" : path === "/" ? "machines" : path.slice(1)}
      </span>
      <span className={connected ? "ml-auto connected" : "ml-auto"}>
        <Cable />
        {connected ? "connected" : "offline"}
      </span>
      <span className="host">
        <Monitor />
        {location.host}
      </span>
    </footer>
  );
}
