// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
const colors = "amber aqua blue brass coral dusk fern gold gray jade lilac mint navy rose ruby teal".split(" ");
const forms = "arch bay cove dune elm fern glen hill isle lake mesa oak peak reef vale wave".split(" ");

type Server = { name: string; node: string };

function defaultName({ name, node }: Server) {
  if (name !== node && !/^[0-9a-f]{32}$/i.test(name)) return name;
  // Use both ends of the worker identity so neighboring IDs get different names.
  const bits = parseInt(node.slice(0, 4), 16) ^ parseInt(node.slice(-4), 16);
  return colors[bits & 15] + "-" + forms[(bits >> 4) & 15] + "-" +
    String((bits >> 8) % 100).padStart(2, "0");
}

export function diskServerNames(servers: Server[]) {
  const labels = new Map<string, string>();
  const used = new Set<string>();
  // Reserve user-chosen names before generating labels. Sorting makes ties
  // independent of worker response order.
  const ordered = [...servers].sort((a, b) =>
    Number(defaultName(b) === b.name) - Number(defaultName(a) === a.name) ||
    a.node.localeCompare(b.node));
  const reserved = new Set(ordered.map(defaultName));
  for (const server of ordered) {
    const base = defaultName(server);
    let label = base;
    let suffix = 2;
    while (used.has(label) || (label !== base && reserved.has(label))) {
      label = base + "-" + suffix++;
    }
    used.add(label);
    labels.set(server.node, label);
  }
  return labels;
}
