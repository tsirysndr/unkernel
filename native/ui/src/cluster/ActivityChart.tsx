// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useState } from "react";

const series = ["Connections", "Shells opened", "Refusals / failures"];
function time(minute: number) {
  return new Date(minute * 60000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
  });
}
export function ActivityChart(
  { activity, minute }: { activity: number[][]; minute: number },
) {
  const [metric, select] = useState(0);
  const [window, setWindow] = useState(30);
  const points = activity.slice(-window).map((bucket) => bucket[metric]);
  const peak = Math.max(1, ...points);
  const start = minute - points.length + 1;
  return (
    <section className="activity-chart" aria-label="Gateway activity">
      <div className="chart-head">
        <h2>Gateway activity</h2>
        <select
          aria-label="Activity time range"
          value={window}
          onChange={(e) => setWindow(Number(e.target.value))}
        >
          {[5, 15, 30].map((n) => <option key={n} value={n}>{n} minutes
          </option>)}
        </select>
      </div>
      <div className="series-controls">
        {series.map((s, i) => (
          <button
            key={s}
            aria-pressed={metric === i}
            onClick={() => select(i)}
          >
            {s}{" "}
            <strong>
              {activity.slice(-window).reduce((sum, b) => sum + b[i], 0)}
            </strong>
          </button>
        ))}
      </div>
      <div className="chart-plot" aria-label={series[metric] + " per minute"}>
        {points.map((v, i) => (
          <div
            className="chart-column"
            key={start + i}
            tabIndex={0}
            aria-label={time(start + i) + ", " + v + " " + series[metric]}
          >
            <div className="chart-tooltip">{time(start + i)} · {v}</div>
            <div
              className="chart-bar"
              style={{ height: (v / peak * 100) + "%" }}
            />
          </div>
        ))}
      </div>
      <div className="chart-axis">
        <span>{time(start)}</span>
        <span>{series[metric]} per minute · peak {Math.max(0, ...points)}</span>
        <span>{time(minute)}</span>
      </div>
    </section>
  );
}
