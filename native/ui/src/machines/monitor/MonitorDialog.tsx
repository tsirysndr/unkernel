// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Skeleton } from "../../shared/Skeleton";
import { useEffect, useRef, useState } from "react";
import type { sample } from "./model";
import "./monitor.css";

function bytes(value?: number): string {
  if (value === undefined || !Number.isFinite(value)) return "—";
  let n = value,
    unit = 0;
  while (n >= 1024 && unit < 4) {
    n /= 1024;
    unit++;
  }
  return (
    n.toLocaleString(undefined, {
      maximumFractionDigits: n < 100 && unit ? 1 : 0,
    }) +
    " " +
    ["B", "KiB", "MiB", "GiB", "TiB"][unit]
  );
}
type Segment = { name: string; value: number };
function Meter({
  label,
  amount,
  segments,
}: {
  label: string;
  amount: string;
  segments: Segment[];
}) {
  return (
    <section className="monitor-metric">
      <header>
        <h3>{label}</h3>
        <span>{amount}</span>
      </header>
      <div className="monitor-track" aria-hidden="true">
        {segments.map((s) => (
          <i
            key={s.name}
            style={{ width: Math.min(100, Math.max(0, s.value)) + "%" }}
          />
        ))}
      </div>
      <div className="monitor-key">
        {segments.map((s) => (
          <span key={s.name}>
            <i />
            {s.name} {Math.round(s.value)}%
          </span>
        ))}
      </div>
    </section>
  );
}
export interface MonitorProps {
  machine: { id: string; name: string; metadata?: { os?: string | null; cpus?: number | null } | null };
  close: () => void;
}
export type Subscribe = (update: (data: ReturnType<typeof sample>) => void, fail: (message: string) => void) => () => void;

export function MonitorDialog({ machine, close, subscribe }: MonitorProps & { subscribe: Subscribe }) {
  const ref = useRef<HTMLDialogElement>(null);
  const [data, setData] = useState<ReturnType<typeof sample>>(),
    [error, setError] = useState(""),
    [attempt, retry] = useState(0);
  const [filter, setFilter] = useState("");
  const os = machine.metadata?.os;
  useEffect(() => {
    const el = ref.current!;
    el.showModal();
    return () => el.close();
  }, []);
  useEffect(() => {
    setError("");
    setData(undefined);
    return subscribe(
      (next) => {
        setData(next);
        setError("");
      },
      setError,
    );
  }, [machine.id, attempt, subscribe]);
  const cpu = data?.pct;
  const cores = machine.metadata?.cpus;
  const query = filter.trim().toLowerCase();
  const visible =
    data?.processes.filter((p) =>
      [String(p.pid), p.user, p.command, p.state].some((field) =>
        field.toLowerCase().includes(query),
      ),
    ) ?? [];
  return (
    <dialog
      ref={ref}
      className="machine-monitor"
      aria-labelledby="monitor-title"
      onCancel={close}
    >
      <header className="monitor-title">
        <h2 id="monitor-title">System · {machine.name}</h2>
        <button autoFocus onClick={close}>
          Close
        </button>
      </header>
      <p className="monitor-sub">
        {[
          cores == null
            ? undefined
            : cores + (cores === 1 ? " vCPU" : " vCPUs"),
          data?.system ?? os,
          data?.host,
          data?.uptime,
          data && Date.now() - data.now > 10_000
            ? "Last measured " + new Date(data.now).toLocaleTimeString()
            : undefined,
        ]
          .filter(Boolean)
          .join(" · ")}
      </p>
      {error && !error.startsWith("Waiting for the guest console") ? (
        <p role="alert">
          {error} <button onClick={() => retry(attempt + 1)}>Retry</button>
        </p>
      ) : (
        !data && (
          <>
            <p role="status">{error || "Waiting for the first guest measurements…"}</p>
            <div aria-hidden="true">
              <Skeleton label="Loading guest measurements" layout="monitor" />
            </div>
          </>
        )
      )}
      {data && (
        <>
          <div className="monitor-grid">
            <Meter
              label="CPU"
              amount={cpu?.[3] !== undefined ? Math.round(100 - cpu[3]) + "%" : "Sampling…"}
              segments={
                cpu
                  ? ["user", "system", "interrupt"].map((name, i) => ({
                      name,
                      value: cpu[i] ?? 0,
                    }))
                  : []
              }
            />
            <Meter
              label={data.legacyFreeBSD ? "Memory (page queues)" : "Memory"}
              amount={
                bytes(data.used) + " of " + bytes(data.total || undefined)
              }
              segments={
                data.total
                  ? data.parts.length
                    ? data.parts.map((v) => ({
                        name: v.name,
                        value: (v.bytes / data.total) * 100,
                      }))
                    : data.used !== undefined
                      ? [
                          {
                            name: "used",
                            value: (data.used / data.total) * 100,
                          },
                        ]
                      : []
                  : []
              }
            />
            {data.disks.map((d) => (
              <Meter
                key={d.mount}
                label={"Disk " + d.mount}
                amount={bytes(d.used) + " of " + bytes(d.total)}
                segments={
                  d.total
                    ? [{ name: "used", value: (d.used / d.total) * 100 }]
                    : []
                }
              />
            ))}
            {data.networks.map((n) => (
              <section className="monitor-metric" key={n.name}>
                <header>
                  <h3>Network {n.name}</h3>
                  <span>
                    ↓ {bytes(n.down)}/s ↑ {bytes(n.up)}/s
                  </span>
                </header>
                <small>
                  received {bytes(n.rx)}, sent {bytes(n.tx)}
                </small>
              </section>
            ))}
          </div>
          <div className="process-tools">
            <h3 className="process-title">
              Processes{" "}
              <span>
                {query && visible.length + " / "}
                {data.processes.length}
              </span>
            </h3>
            <label className="monitor-search">
              <svg aria-hidden="true" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="currentColor" strokeWidth="2"><circle cx="10.5" cy="10.5" r="7.5" /><path d="m16 16 5 5" /></svg>
              <input
                type="search"
                aria-label="Filter processes"
                placeholder="Filter processes…"
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
              />
            </label>
          </div>
          <div
            className="monitor-processes"
            tabIndex={0}
            aria-label="Guest process list"
          >
            <table>
              <thead>
                <tr>
                  {[
                    "PID",
                    "User",
                    "CPU%",
                    "RSS",
                    "State",
                    "Time",
                    "Command",
                  ].map((k) => (
                    <th key={k}>{k}</th>
                  ))}
                </tr>
              </thead>
              <tbody>
                {query && !visible.length && (
                  <tr>
                    <td colSpan={7}>No matching processes</td>
                  </tr>
                )}
                {visible.map((p) => (
                  <tr key={p.pid}>
                    <td>{p.pid}</td>
                    <td>{p.user}</td>
                    <td>{p.cpu?.toFixed(1) ?? "—"}</td>
                    <td>{bytes(p.rss)}</td>
                    <td>{p.state}</td>
                    <td>{p.time}</td>
                    <td>{p.command}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </>
      )}
    </dialog>
  );
}
