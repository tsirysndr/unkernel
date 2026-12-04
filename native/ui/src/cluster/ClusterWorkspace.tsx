// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Skeleton } from "../shared/Skeleton";
import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  ArrowRight,
  Fingerprint,
  LayoutGrid,
  LogOut,
  PanelLeft,
  Pause,
  Play,
  Search,
  Server,
} from "lucide-react";
import { streamEvents } from "../shared/events";
import { json } from "../shared/client";
import { ActivityChart } from "./ActivityChart";
import { ClientInventory, type Clients } from "./ClientInventory";
import "./cluster.css";

type Worker = {
  slot: string;
  identity: string | null;
  assigned: number;
  report?: {
    checked: number;
    capacity: { cpus: number; memory_bytes: number; disk_bytes: number } | null;
  };
};
type Placement = {
  guest: string | null;
  fingerprint: string;
  slot: string;
  admitted_at: number | null;
};
type Event = {
  id: number;
  timestamp: number;
  event: string;
  fingerprint: string | null;
  reason: string | null;
};
type Snapshot = {
  activity: number[][];
  minute: number;
  clients: Clients;
  inventory_complete: boolean;
  paused: boolean;
  registered: number;
  recent: number;
  max_registered: number;
  hourly_limit: number;
  workers: Worker[];
  placements: Placement[];
  events: Event[];
};
const tabs = {
  Overview: LayoutGrid,
  Workers: Server,
  Clients: Fingerprint,
  Placements: LayoutGrid,
  Logs: Activity,
};
type Tab = keyof typeof tabs;
const storage = "unkernel.cluster.admin";
function saved() {
  try {
    return sessionStorage.getItem(storage) ?? "";
  } catch {
    return "";
  }
}
function date(time: number | null) {
  return time === null ? "Unknown" : new Date(time * 1000).toLocaleString();
}
class Unauthorized extends Error {}
async function api(path: string, token: string, init?: RequestInit) {
  const headers = new Headers(init?.headers);
  headers.set("Authorization", "Bearer " + token);
  const r = await fetch("/v1/admin/" + path, {
    ...init,
    headers,
    cache: "no-store",
    redirect: "error",
  });
  if (r.status === 401) {
    throw new Unauthorized("Access denied. Check the coordinator admin token.");
  }
  if (!r.ok) throw new Error("Coordinator returned HTTP " + r.status);
  return r;
}
async function read(
  token: string,
  filter: string,
  signal?: AbortSignal,
): Promise<Snapshot> {
  return (
    await api("cluster?fingerprint=" + encodeURIComponent(filter), token, {
      signal,
    })
  ).json();
}

export function ClusterWorkspace() {
  const client = useQueryClient();
  useEffect(() => {
    document.title = "unkernel control · Cluster";
  }, []);
  const [token, setToken] = useState(saved);
  const [value, setValue] = useState("");
  const [tab, setTab] = useState<Tab>("Clients");
  const [search, setSearch] = useState("");
  const [sidebar, showSidebar] = useState(
    () => !matchMedia("(max-width: 760px)").matches,
  );
  const [kind, setKind] = useState("All events");
  const [reason, setReason] = useState("");
  const [live, setLive] = useState(false);
  const searchable = tab === "Placements" || tab === "Logs";
  const filter = searchable ? search.trim() : "";
  const valid = /^[a-f0-9]{0,64}$/i.test(filter);
  const snapshot = useQuery({
    queryKey: ["cluster", filter],
    queryFn: ({ signal }) => read(token, filter, signal),
    enabled: !!token && valid,
  });
  useEffect(() => {
    if (!token || !valid) return;
    return streamEvents(
      () => "/v1/admin/events?fingerprint=" + encodeURIComponent(filter),
      token,
      (type, raw) => {
        if (type === "cluster") {
          client.setQueryData(["cluster", filter], JSON.parse(raw));
        }
      },
      () => remember(""),
      setLive,
    );
  }, [token, valid, filter, client]);
  function remember(next: string) {
    try {
      if (next) sessionStorage.setItem(storage, next);
      else sessionStorage.removeItem(storage);
    } catch {
      /* tab memory still works */
    }
    client.removeQueries({ queryKey: ["cluster"] });
    setLive(false);
    setToken(next);
    setValue("");
  }
  const login = useMutation({
    mutationFn: (key: string) => read(key, ""),
    onSuccess: (data, key) => {
      remember(key);
      client.setQueryData(["cluster", ""], data);
    },
  });
  const policy = useMutation({
    mutationFn: (paused: boolean) =>
      api("registrations", token, json("PUT", { paused })),
    onSuccess: () => client.invalidateQueries({ queryKey: ["cluster"] }),
  });
  const denied = snapshot.error instanceof Unauthorized ||
    policy.error instanceof Unauthorized;
  const connected = !!token && !denied;
  const data = snapshot.data;
  const logRows = (data?.events ?? []).filter((e) =>
    (kind === "All events" || e.event === kind) &&
    [e.event, e.fingerprint, e.reason].some((v) =>
      v?.toLowerCase().includes(reason.trim().toLowerCase())
    )
  );
  function logout() {
    remember("");
    setTab("Clients");
    setSearch("");
    policy.reset();
    login.reset();
  }
  return (
    <div
      className={"shell cluster-shell " +
        (sidebar ? "sidebar-visible" : "sidebar-hidden")}
    >
      <header className="layoutbar">
        <span className="brand">
          unkernel <span className="brand-control">control</span>
        </span>
        <div role="group" aria-label="Panel layout">
          <button
            aria-label="Toggle sidebar"
            aria-pressed={sidebar}
            onClick={() => showSidebar(!sidebar)}
          >
            <PanelLeft />
          </button>
        </div>
      </header>
      {sidebar && (
        <aside className="sidebar">
          <div className="sidebody">
            <nav aria-label="Cluster navigation">
              <div className="navlabel">Cluster</div>
              {(Object.keys(tabs) as Tab[]).map((name) => {
                const Icon = tabs[name];
                return (
                  <button
                    key={name}
                    disabled={!connected}
                    aria-current={tab === name ? "page" : undefined}
                    onClick={() => {
                      setTab(name);
                      if (matchMedia("(max-width: 760px)").matches) {
                        showSidebar(false);
                      }
                    }}
                  >
                    <Icon />
                    {name}
                  </button>
                );
              })}
            </nav>
            {connected && (
              <div className="sidefoot">
                <button onClick={logout}>
                  <LogOut />
                  Disconnect
                </button>
              </div>
            )}
          </div>
        </aside>
      )}
      <div className="workspace">
        <main className="content">
          <div className="frame">
            {!connected
              ? (
                <div className="access">
                  <div className="eyebrow">Coordinator access</div>
                  <h1>Connect to cluster</h1>
                  <p className="sub">{location.host}</p>
                  <form
                    className="accessform"
                    onSubmit={(e) => {
                      e.preventDefault();
                      policy.reset();
                      login.mutate(value.trim());
                    }}
                  >
                    <label htmlFor="admin-token">Coordinator admin token</label>
                    <input
                      id="admin-token"
                      type="password"
                      autoComplete="off"
                      required
                      value={value}
                      onChange={(e) => setValue(e.target.value)}
                    />
                    {(login.error || denied) && (
                      <p role="alert">
                        {login.error?.message ??
                          "Admin session expired. Connect again."}
                      </p>
                    )}
                    <button
                      className="primary"
                      disabled={!value.trim() || login.isPending}
                    >
                      Connect <ArrowRight />
                    </button>
                  </form>
                </div>
              )
              : (
                <div className="page dashboard">
                  <div className="crumb">
                    <Server />
                    {location.host}
                    <span>/</span>Cluster
                  </div>
                  <div className="heading">
                    <h1>{tab}</h1>
                    {tab === "Overview" && data && (
                      <button
                        disabled={policy.isPending || !!snapshot.error}
                        onClick={() => policy.mutate(!data.paused)}
                      >
                        {data.paused ? <Play /> : <Pause />}
                        {data.paused ? "Resume" : "Pause"} new registrations
                      </button>
                    )}
                  </div>
                  {searchable && (
                    <label className="search-box">
                      <Search />
                      <input
                        aria-label="SSH fingerprint prefix"
                        placeholder="Search by SSH fingerprint prefix…"
                        value={search}
                        onChange={(e) => setSearch(e.target.value)}
                      />
                    </label>
                  )}
                  {!valid
                    ? <p role="alert">Enter up to 64 hexadecimal characters.</p>
                    : snapshot.error
                    ? <p role="alert">{snapshot.error.message}</p>
                    : !data
                    ? (
                      <Skeleton
                        label={"Loading cluster " + tab.toLowerCase()}
                        layout={tab === "Overview" || tab === "Clients"
                          ? "cards"
                          : "rows"}
                      />
                    )
                    : (
                      <>
                        {tab === "Overview" && (
                          <>
                            <div className="cluster-metrics">
                              {[
                                [
                                  "Registration policy",
                                  data.paused
                                    ? "Paused"
                                    : data.recent >= data.hourly_limit ||
                                        data.registered >= data.max_registered
                                    ? "Budget exhausted"
                                    : "Open",
                                ],
                                [
                                  "New keys · last hour",
                                  data.recent + " / " + data.hourly_limit,
                                ],
                                [
                                  "Remaining this hour",
                                  Math.max(0, data.hourly_limit - data.recent),
                                ],
                                [
                                  "Registered keys",
                                  data.registered + " / " + data.max_registered,
                                ],
                              ].map(([name, v]) => (
                                <div key={name}>
                                  <span>{name}</span>
                                  <strong>{v}</strong>
                                </div>
                              ))}
                            </div>
                            <p className="sub">
                              Workers check CPU, memory and disk capacity at
                              admission.
                            </p>
                            {policy.error && (
                              <p role="alert">{policy.error.message}</p>
                            )}
                          </>
                        )}
                        {tab === "Clients" && (
                          <>
                            <ActivityChart
                              activity={data.activity}
                              minute={data.minute}
                            />
                            <ClientInventory
                              clients={data.clients}
                              complete={data.inventory_complete}
                            />
                          </>
                        )}
                        {tab === "Workers" && (
                          <div className="cluster-table">
                            <table>
                              <thead>
                                <tr>
                                  {[
                                    "Worker",
                                    "Node ID",
                                    "Assigned keys",
                                    "Available CPU / RAM / disk",
                                    "Last report",
                                  ].map((h) => <th key={h}>{h}</th>)}
                                </tr>
                              </thead>
                              <tbody>
                                {data.workers.map((w) => (
                                  <tr key={w.slot}>
                                    <td>
                                      {w.slot === "primary"
                                        ? "Primary"
                                        : w.slot.slice(0, 12)}
                                    </td>
                                    <td>
                                      {w.identity ?? "Unregistered primary"}
                                    </td>
                                    <td>{w.assigned}</td>
                                    <td>
                                      {w.report?.capacity
                                        ? (
                                          [
                                            w.report.capacity.cpus + " vCPUs",
                                            (
                                              w.report.capacity.memory_bytes /
                                              1048576
                                            ).toFixed(0) + " MiB",
                                            (
                                              w.report.capacity.disk_bytes /
                                              1073741824
                                            ).toFixed(1) + " GiB",
                                          ].join(" / ")
                                        )
                                        : w.report
                                        ? (
                                          "Report unavailable"
                                        )
                                        : (
                                          <Skeleton
                                            label="Checking worker capacity"
                                            layout="inline"
                                          />
                                        )}
                                    </td>
                                    <td>{date(w.report?.checked ?? null)}</td>
                                  </tr>
                                ))}
                              </tbody>
                            </table>
                          </div>
                        )}
                        {tab === "Placements" && (
                          <div className="cluster-table">
                            <table>
                              <caption>Latest placements · up to 100</caption>
                              <thead>
                                <tr>
                                  <th>SSH fingerprint</th>
                                  <th>Guest profile</th>
                                  <th>Owning worker</th>
                                  <th>Registered</th>
                                </tr>
                              </thead>
                              <tbody>
                                {data.placements.map((p) => (
                                  <tr
                                    key={p.fingerprint + ":" + (p.guest ?? "")}
                                  >
                                    <td>{p.fingerprint}</td>
                                    <td>{p.guest ?? "Primary"}</td>
                                    <td>{p.slot}</td>
                                    <td>{date(p.admitted_at)}</td>
                                  </tr>
                                ))}
                              </tbody>
                            </table>
                            {!data.placements.length && (
                              <p>No matching placements.</p>
                            )}
                          </div>
                        )}
                        {tab === "Logs" && (
                          <div className="cluster-table">
                            <div className="cluster-filters">
                              <label>
                                Event{" "}
                                <select
                                  value={kind}
                                  onChange={(e) => setKind(e.target.value)}
                                >
                                  {Array.from(
                                    new Set([
                                      "All events",
                                      kind,
                                      ...data.events.map((e) => e.event),
                                    ]),
                                  ).map((k) => <option key={k}>{k}</option>)}
                                </select>
                              </label>
                              <label>
                                Search logs{" "}
                                <input
                                  type="search"
                                  value={reason}
                                  placeholder="Event, reason, fingerprint…"
                                  onChange={(e) => setReason(e.target.value)}
                                />
                              </label>
                            </div>
                            <table>
                              <caption>
                                Latest 100 gateway events · newest first
                              </caption>
                              <thead>
                                <tr>
                                  <th>Time</th>
                                  <th>Event</th>
                                  <th>Reason</th>
                                  <th>SSH fingerprint</th>
                                </tr>
                              </thead>
                              <tbody>
                                {logRows.map((e) => (
                                  <tr key={e.id}>
                                    <td>{date(e.timestamp)}</td>
                                    <td>{e.event}</td>
                                    <td>{e.reason ?? "—"}</td>
                                    <td>{e.fingerprint ?? "—"}</td>
                                  </tr>
                                ))}
                              </tbody>
                            </table>
                            {!logRows.length && <p>No matching events.</p>}
                          </div>
                        )}
                      </>
                    )}
                </div>
              )}
          </div>
        </main>
      </div>
      <footer className="statusline">
        <b className="mode">ADMIN</b>
        <span>cluster/{connected ? tab.toLowerCase() : "access"}</span>
        <span className="ml-auto">
          {connected ? (live ? "● Live" : "Connecting…") : location.host}
        </span>
      </footer>
    </div>
  );
}
