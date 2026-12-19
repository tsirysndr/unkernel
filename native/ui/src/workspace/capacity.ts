// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export function capacity(bytes: number | null | undefined) {
  if (bytes == null) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  const index = Math.min(Math.floor(Math.log2(bytes) / 10), units.length - 1);
  return (bytes / 1024 ** index).toLocaleString(undefined, { maximumFractionDigits: 1 }) + " " + units[index];
}
