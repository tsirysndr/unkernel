// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useState } from "react";
import { Skeleton } from "../shared/Skeleton";
import { Search } from "lucide-react";

type Guest = { os: string; state: string | null; worker: string };
export type Clients = Record<string, Guest[]>;

function fingerprint(hex: string) {
  const bytes = hex.match(/../g) ?? [];
  return "SHA256:" +
    btoa(String.fromCharCode(...bytes.map((b) => parseInt(b, 16)))).replace(
      /=+$/,
      "",
    );
}

export function ClientInventory(
  { clients, complete }: { clients: Clients; complete: boolean },
) {
  const [search, setSearch] = useState("");
  const [os, setOS] = useState("");
  const [state, setState] = useState("");
  const rows = Object.entries(clients);
  const counts = new Map(
    ["alpine", "debian", "freebsd", "netbsd", "nixos", "openbsd", "xnu"].map(
      (os) => [os, { spawned: 0, current: 0 }],
    ),
  );
  let machines = 0;
  for (const [, guests] of rows) {
    for (const os of new Set(guests.map((g) => g.os))) {
      const count = counts.get(os) ?? { spawned: 0, current: 0 };
      count.spawned++;
      counts.set(os, count);
    }
    for (const g of guests) {
      if (g.state !== null) {
        machines++;
        counts.get(g.os)!.current++;
      }
    }
  }
  const visible = rows.filter(([hex, guests]) =>
    (hex + " " + fingerprint(hex)).toLowerCase().includes(
      search.trim().toLowerCase(),
    ) &&
    guests.some((g) =>
      (!os || g.os === os) && (!state || (g.state ?? "deleted") === state)
    )
  );
  const states = new Set(
    rows.flatMap(([, guests]) => guests.map((g) => g.state ?? "deleted")),
  );
  if (state) states.add(state);
  const maxMachines = Math.max(
    1,
    ...Array.from(counts.values(), (c) => c.current),
  );
  if (!complete && rows.length === 0) {
    return (
      <section aria-busy="true">
        <p className="sub">Waiting for worker inventories…</p>
        <Skeleton label="Loading client and machine totals" layout="cards" />
        <Skeleton label="Loading guest profiles" layout="rows" />
      </section>
    );
  }
  return (
    <>
      {!complete && (
        <p role="status">
          Waiting for a complete worker inventory. Counts below cover responding
          workers.
        </p>
      )}
      <div className="cluster-metrics">
        <div>
          <span>Distinct clients</span>
          <strong>{rows.length}</strong>
        </div>
        <div>
          <span>Current machines</span>
          <strong>{machines}</strong>
        </div>
      </div>
      <label className="search-box">
        <Search />
        <input
          aria-label="Filter client fingerprints"
          placeholder="Filter client fingerprints…"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
      </label>
      <div className="cluster-filters">
        <label>
          OS{" "}
          <select value={os} onChange={(e) => setOS(e.target.value)}>
            <option value="">All OSes</option>
            {Array.from(counts.keys(), (k) => <option key={k}>{k}</option>)}
          </select>
        </label>
        <label>
          State{" "}
          <select value={state} onChange={(e) => setState(e.target.value)}>
            <option value="">All states</option>
            {Array.from(states).sort().map((k) => <option key={k}>{k}</option>)}
          </select>
        </label>
        {(os || state || search) && (
          <button
            onClick={() => {
              setOS("");
              setState("");
              setSearch("");
            }}
          >
            Clear filters
          </button>
        )}
      </div>
      <div className="cluster-table">
        <table>
          <thead>
            <tr>
              <th>SSH key fingerprint</th>
              <th>Machines</th>
              <th>OS spawned · current state</th>
            </tr>
          </thead>
          <tbody>
            {visible.map(([hex, guests]) => (
              <tr key={hex}>
                <td>{fingerprint(hex)}</td>
                <td>{guests.filter((g) => g.state !== null).length}</td>
                <td>
                  {guests.map((g) => g.os + " (" + (g.state ?? "deleted") + ")")
                    .sort().join(", ")}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        {!visible.length && <p>No matching clients.</p>}
      </div>
      <div className="cluster-table">
        <table>
          <thead>
            <tr>
              <th>OS</th>
              <th>Clients that spawned</th>
              <th>Current machines</th>
            </tr>
          </thead>
          <tbody>
            {Array.from(counts, ([os, count]) => (
              <tr key={os}>
                <td>{os}</td>
                <td>{count.spawned}</td>
                <td>
                  {count.current}
                  <span className="os-meter" aria-hidden="true">
                    <i
                      style={{
                        width: (100 * count.current / maxMachines) + "%",
                      }}
                    />
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}
