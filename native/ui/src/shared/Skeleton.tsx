// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import "./skeleton.css";

type Layout = "rows" | "cards" | "monitor" | "sidebar" | "inline" | "console";

export function Skeleton({
  label,
  layout = "rows",
}: {
  label: string;
  layout?: Layout;
}) {
  const count = {
    rows: 5,
    cards: 4,
    monitor: 4,
    sidebar: 3,
    inline: 1,
    console: 2,
  }[layout];
  return (
    <div
      className={"skeleton skeleton-" + layout}
      role="status"
      aria-label={label}
    >
      {Array.from({ length: count }, (_, i) => (
        <div className="skeleton-item" aria-hidden="true" key={i}>
          <span />
          <span />
        </div>
      ))}
      {layout === "monitor" && (
        <div className="skeleton-processes" aria-hidden="true">
          <span />
          <span />
          <span />
          <span />
        </div>
      )}
    </div>
  );
}
