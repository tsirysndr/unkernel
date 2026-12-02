// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Skeleton } from "../shared/Skeleton";
import {
  ArrowUpRight,
  ChevronLeft,
  ChevronRight,
  Cpu,
  LayoutGrid,
  List,
  Plus,
  Search,
  Server,
  Terminal,
} from "lucide-react";
import { useShortcuts } from "../app/shortcuts";
import { useEffect, useRef, useState } from "react";
import { atom, useAtom } from "jotai";
import { Link } from "@tanstack/react-router";
import { useQuery } from "@tanstack/react-query";
import { machines } from "./api";
import { MachineBadge } from "./components/MachineBadge";
import {
  OsIcon,
  osName,
  memory,
  diskNames,
  diskSummary,
} from "./components/GuestMetadata";
import "./dashboard.css";

const pageSize = 12;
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
  const [page, setPage] = useState(1);
  const rows = result.data ?? [];
  const shown = rows.filter(
    (m) =>
      matchesGroup(m.state, group) &&
      [
        m.name,
        String(m.id),
        m.command,
        m.state,
        ...(m.metadata ? [osName(m.metadata), diskNames(m.metadata)] : []),
      ].some((v) => v.toLowerCase().includes(filter.trim().toLowerCase())),
  );
  const pages = Math.max(1, Math.ceil(shown.length / pageSize));
  const current = Math.min(page, pages);
  const start = (current - 1) * pageSize;
  const visible = shown.slice(start, start + pageSize);
  useEffect(() => {
    if (page > pages) setPage(pages);
  }, [page, pages]);
  function changePage(next: number) {
    setPage(next);
    search.current?.closest("main")?.scrollTo({ top: 0 });
  }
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
      <div className="inventory-controls">
        <nav className="resource-tabs" aria-label="Filter by state">
          {groups.map((g) => (
            <button
              key={g}
              aria-pressed={group === g}
              onClick={() => {
                setPage(1);
                setGroup(g);
              }}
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
              onChange={(e) => {
                setPage(1);
                setFilter(e.target.value);
              }}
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
        {pages > 1 && (
          <nav className="inventory-pages" aria-label="Machine pages">
            <span aria-live="polite">
              {start + 1}–{start + visible.length} of {shown.length}
            </span>
            <button
              aria-label="Previous page"
              disabled={current === 1}
              onClick={() => changePage(current - 1)}
            >
              <ChevronLeft />
            </button>
            <span>
              Page {current} of {pages}
            </span>
            <button
              aria-label="Next page"
              disabled={current === pages}
              onClick={() => changePage(current + 1)}
            >
              <ChevronRight />
            </button>
          </nav>
        )}
      </div>
      {result.error ? (
        <p role="alert">{result.error.message}</p>
      ) : result.isPending ? (
        <Skeleton
          label="Loading machines"
          layout={view === "cards" ? "cards" : "rows"}
        />
      ) : !shown.length ? (
        <div className="resource-empty">
          <Cpu />
          <strong>
            {rows.length ? "No matching machines" : "No machines yet"}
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
          {visible.map((m) => (
            <Link
              key={m.id}
              className="resource-card"
              to="/machines/$id"
              params={{ id: String(m.id) }}
            >
              <div className="card-top">
                <span className="inventory-os">
                  <span className="resource-icon">
                    <OsIcon meta={m.metadata} />
                  </span>
                  {m.metadata ? osName(m.metadata) : m.command}
                </span>
                <MachineBadge state={m.state} />
              </div>
              <h2>
                {m.name} <ArrowUpRight />
              </h2>
              {m.metadata && (
                <dl className="guest-specs">
                  <div>
                    <dt>vCPUs</dt>
                    <dd>{m.metadata.cpus}</dd>
                  </div>
                  <div>
                    <dt>Memory</dt>
                    <dd>{memory(m.metadata)}</dd>
                  </div>
                  <div>
                    <dt>Disk</dt>
                    <dd title={diskNames(m.metadata)}>
                      {diskSummary(m.metadata)}
                    </dd>
                  </div>
                </dl>
              )}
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
        <div className="panel inventory-table">
          <table>
            <thead>
              <tr>
                <th>Machine</th>
                <th>OS</th>
                <th>vCPUs</th>
                <th>Memory</th>
                <th>Disk</th>
                <th>Command</th>
                <th>State</th>
                <th>Exit</th>
              </tr>
            </thead>
            <tbody>
              {visible.map((m) => (
                <tr key={m.id}>
                  <td>
                    <Link to="/machines/$id" params={{ id: String(m.id) }}>
                      {m.name} <ArrowUpRight />
                    </Link>
                  </td>
                  <td>
                    {m.metadata ? (
                      <span className="inventory-os">
                        <OsIcon meta={m.metadata} />
                        {osName(m.metadata)}
                      </span>
                    ) : (
                      "—"
                    )}
                  </td>
                  <td>{m.metadata?.cpus ?? "—"}</td>
                  <td>{m.metadata ? memory(m.metadata) : "—"}</td>
                  <td title={m.metadata ? diskNames(m.metadata) : undefined}>
                    {m.metadata ? diskSummary(m.metadata) : "—"}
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
