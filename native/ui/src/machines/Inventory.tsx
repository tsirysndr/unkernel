// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import {
  ArrowUpRight,
  Cpu,
  LayoutGrid,
  List,
  Plus,
  Search,
  Server,
  Terminal,
} from "lucide-react";
import { useShortcuts } from "../app/shortcuts";
import { useRef, useState } from "react";
import { atom, useAtom } from "jotai";
import { Link } from "@tanstack/react-router";
import { useQuery } from "@tanstack/react-query";
import { machines, machineNumber } from "./api";
import { MachineBadge } from "./components/MachineBadge";
import "./dashboard.css";

const viewAtom = atom<"cards" | "list">("cards");
const groups = ["All", "Running", "Paused", "Inactive"] as const;
type Group = (typeof groups)[number];
function matchesGroup(state: string, group: Group) {
  if (group === "All") return true;
  if (group === "Inactive")
    return !["running", "paused", "stopping"].includes(state);
  return state === group.toLowerCase();
}
export function Inventory() {
  const result = useQuery(machines);
  const [filter, setFilter] = useState(""),
    [group, setGroup] = useState<Group>("All");
  const [view, setView] = useAtom(viewAtom);
  const search = useRef<HTMLInputElement>(null);
  useShortcuts({ "/": () => search.current?.focus() });
  const rows = result.data ?? [];
  const shown = rows.filter(
    (m) =>
      matchesGroup(m.state, group) &&
      [`machine-${machineNumber(m.id)}`, m.command, m.state].some((v) =>
        v.includes(filter.trim().toLowerCase()),
      ),
  );
  return (
    <div className="page dashboard">
      <div className="crumb">
        <Server /> {location.host}
        <span>/</span>Workspace
      </div>
      <div className="heading">
        <h1>Machines</h1>
        <Link className="button primary" to="/new">
          <Plus /> New machine
        </Link>
      </div>
      <nav className="resource-tabs" aria-label="Filter by state">
        {groups.map((g) => (
          <button
            key={g}
            aria-pressed={group === g}
            onClick={() => setGroup(g)}
          >
            {g}
            <small>
              {result.data
                ? rows.filter((m) => matchesGroup(m.state, g)).length
                : "—"}
            </small>
          </button>
        ))}
      </nav>
      <div className="resource-tools">
        <label className="search-box">
          <Search />
          <input
            ref={search}
            aria-label="Filter machines"
            placeholder="Find a machine…"
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
          />
          <kbd>/</kbd>
        </label>
        <div className="view-switch" aria-label="Inventory layout">
          {(["cards", "list"] as const).map((v) => (
            <button
              key={v}
              aria-label={v === "cards" ? "Card view" : "List view"}
              aria-pressed={v === view}
              onClick={() => setView(v)}
            >
              {v === "cards" ? <LayoutGrid /> : <List />}
            </button>
          ))}
        </div>
      </div>
      {result.error ? (
        <p role="alert">{result.error.message}</p>
      ) : !shown.length ? (
        <div className="resource-empty">
          <Cpu />
          <strong>
            {result.isPending
              ? "Loading machines…"
              : rows.length
                ? "No matching machines"
                : "No machines yet"}
          </strong>
          {!result.isPending &&
            (rows.length ? (
              <button
                onClick={() => {
                  setFilter("");
                  setGroup("All");
                }}
              >
                Clear filters
              </button>
            ) : (
              <Link className="button" to="/new">
                <Plus />
                Create a machine
              </Link>
            ))}
        </div>
      ) : view === "cards" ? (
        <div className="resource-grid">
          {shown.map((m) => (
            <Link
              key={m.id}
              className="resource-card"
              to="/machines/$id"
              params={{ id: String(m.id) }}
            >
              <div className="card-top">
                <span className="resource-icon">
                  <Cpu />
                </span>
                <MachineBadge state={m.state} />
              </div>
              <h2>
                machine-{machineNumber(m.id)} <ArrowUpRight />
              </h2>
              <div className="card-foot">
                <span>
                  <Terminal />
                  {m.command}
                </span>
                <span>Exit {m.exit_code ?? "—"}</span>
              </div>
            </Link>
          ))}
        </div>
      ) : (
        <div className="panel">
          <table>
            <thead>
              <tr>
                <th>Machine</th>
                <th>Command</th>
                <th>State</th>
                <th>Exit</th>
              </tr>
            </thead>
            <tbody>
              {shown.map((m) => (
                <tr key={m.id}>
                  <td>
                    <Link to="/machines/$id" params={{ id: String(m.id) }}>
                      machine-{machineNumber(m.id)} <ArrowUpRight />
                    </Link>
                  </td>
                  <td>{m.command}</td>
                  <td>
                    <MachineBadge state={m.state} />
                  </td>
                  <td>{m.exit_code ?? "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}
