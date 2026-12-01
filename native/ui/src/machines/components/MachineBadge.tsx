// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

export function MachineBadge({ state }: { state: string }) {
  return (
    <span className={"badge " + state}>
      <i />
      {state}
    </span>
  );
}
