// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";

export function ConsoleDivider({
  resize,
}: {
  resize: (percent: number) => void;
}) {
  const handle = useRef<HTMLDivElement>(null);
  const drag = useRef<{ pointer: number; offset: number } | null>(null);
  const [percent, setPercent] = useState(36);

  useEffect(() => {
    const dock = handle.current!.parentElement!;
    const workspace = dock.parentElement!;
    const observer = new ResizeObserver(() => {
      if (workspace.clientHeight)
        setPercent(
          Math.round((100 * dock.offsetHeight) / workspace.clientHeight),
        );
    });
    observer.observe(dock);
    observer.observe(workspace);
    return () => observer.disconnect();
  }, []);

  const clamp = (value: number) => resize(Math.max(15, Math.min(85, value)));
  return (
    <div
      ref={handle}
      className="console-divider"
      role="separator"
      aria-label="Resize console pane"
      aria-controls="bottom-panel"
      aria-orientation="horizontal"
      aria-valuemin={15}
      aria-valuemax={85}
      aria-valuenow={percent}
      aria-valuetext={percent + "% of workspace"}
      tabIndex={0}
      onPointerDown={(e) => {
        if (!e.isPrimary || e.button !== 0) return;
        const dock = e.currentTarget.parentElement!;
        drag.current = {
          pointer: e.pointerId,
          offset: e.clientY - dock.getBoundingClientRect().top,
        };
        e.currentTarget.setPointerCapture(e.pointerId);
      }}
      onPointerMove={(e) => {
        if (drag.current?.pointer !== e.pointerId) return;
        const workspace =
          e.currentTarget.parentElement!.parentElement!.getBoundingClientRect();
        if (workspace.height)
          clamp(
            (100 * (workspace.bottom - e.clientY + drag.current.offset)) /
              workspace.height,
          );
      }}
      onLostPointerCapture={() => {
        drag.current = null;
      }}
      onKeyDown={(e) => {
        const dock = e.currentTarget.parentElement!;
        const current = Math.round(
          (100 * dock.offsetHeight) / dock.parentElement!.clientHeight,
        );
        const next = {
          ArrowUp: current + 5,
          ArrowDown: current - 5,
          Home: 15,
          End: 85,
        }[e.key];
        if (next === undefined) return;
        e.preventDefault();
        clamp(next);
      }}
    />
  );
}
