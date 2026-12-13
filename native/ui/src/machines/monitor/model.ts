// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

export type Process = {
  pid: number;
  user: string;
  cpu?: number;
  rss: number;
  state: string;
  time: string;
  command: string;
};
type Counter = { rx: number; tx: number };
export function sample(lines: string[], now: number, prev?: Previous) {
  const cpu: number[] = [],
    parts: { name: string; bytes: number }[] = [];
  const nets = new Map<string, Counter>(),
    ticks = new Map<string, number>();
  const processes: Process[] = [],
    disks: { mount: string; total: number; used: number }[] = [];
  let system = "",
    host = "",
    uptime = "",
    total = 0,
    used: number | undefined,
    free: number | undefined,
    pct: number[] | undefined;
  for (const line of lines) {
    const [tag, ...fields] = line.trim().split(/\s+/);
    const n = fields.map(Number);
    switch (tag) {
      case "SYS":
        [, system = "", host = ""] = line.split("\t");
        break;
      case "UP":
        uptime = fields.join(" ").replace(/^.*?\bup /, "up ");
        break;
      case "MEM":
        [total = 0, used] = n;
        break;
      case "FREE":
        free = n[0];
        break;
      case "TOTAL":
        total = n[0] ?? 0;
        break;
      case "PART":
        if (fields.length < 2) break;
        parts.push({ name: fields[0]!, bytes: n[1]! });
        break;
      case "CPU":
        cpu.push(...n);
        break;
      case "PCT":
        pct = n;
        break;
      case "DISK":
        if (fields.length < 3) break;
        disks.push({ mount: fields[0]!, total: n[1]!, used: n[2]! });
        break;
      case "NET":
        if (fields.length < 3) break;
        nets.set(fields[0]!, { rx: n[1]!, tx: n[2]! });
        break;
      case "PROC":
        if (fields.length >= 7 && Number.isFinite(n[0]!)) {
          processes.push({
            pid: n[0]!,
            user: fields[1]!,
            cpu: n[2]!,
            rss: n[3]! * 1024,
            state: fields[4]!,
            time: fields[5]!,
            command: fields.slice(6).join(" "),
          });
        }
        break;
      case "LPROC": {
        if (fields.length < 8 || !(n[5]! > 0)) break;
        const key = fields[0]! + "/" + fields[6]!,
          old = prev?.ticks.get(key);
        ticks.set(key, n[2]!);
        const sec = Math.floor(n[2]! / n[5]!);
        processes.push({
          pid: n[0]!,
          user: fields[1]!,
          cpu:
            prev && old !== undefined
              ? (((n[2]! - old) / n[5]!) * 100000) / (now - prev.now)
              : undefined,
          rss: n[3]!,
          state: fields[4]!,
          time: Math.floor(sec / 60) + ":" + String(sec % 60).padStart(2, "0"),
          command: fields.slice(7).join(" "),
        });
        break;
      }
    }
  }
  if (!pct && cpu.length && prev?.cpu.length === cpu.length) {
    const delta = cpu.map((n, i) => Math.max(0, n - prev.cpu[i]!)),
      sum = delta.reduce((a, b) => a + b, 0);
    if (sum) pct = delta.map((n) => (100 * n) / sum);
  }
  // Older FreeBSD workers reported cumulative pages freed as available RAM.
  const legacyFreeBSD = used === undefined && system?.startsWith("FreeBSD ");
  if (legacyFreeBSD) {
    if (["active", "inactive", "wired"].every(name => parts.some(p => p.name === name))) {
      used = parts.reduce((sum, part) => sum + part.bytes, 0);
    }
  } else if (used === undefined && free !== undefined && free >= 0 && free <= total && total) {
    used = total - free;
  }
  processes.sort(
    (a, b) => (b.cpu ?? 0) - (a.cpu ?? 0) || b.rss - a.rss || a.pid - b.pid,
  );
  const networks = Array.from(nets, ([name, { rx, tx }]) => {
    const old = prev?.nets.get(name),
      secs = prev ? (now - prev.now) / 1000 : 0;
    return {
      name,
      rx,
      tx,
      down: old && secs > 0 ? Math.max(0, rx - old.rx) / secs : undefined,
      up: old && secs > 0 ? Math.max(0, tx - old.tx) / secs : undefined,
    };
  });
  return {
    system,
    host,
    uptime,
    total,
    used,
    legacyFreeBSD,
    parts,
    cpu,
    pct,
    nets,
    networks,
    ticks,
    processes,
    disks,
    now,
  };
}
type Previous = {
  now: number;
  ticks: Map<string, number>;
  cpu: number[];
  nets: Map<string, Counter>;
};
