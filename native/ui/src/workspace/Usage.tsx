// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useId, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { IconCalendar, IconCheck, IconChevronDown, IconChevronLeft, IconChevronRight } from "@tabler/icons-react";
import { authenticate, workspace } from "./session";
import { Skeleton } from "../shared/Skeleton";
import "./usage.css";

const day = 86400;
type Range = { start: number; end: number }; // UTC seconds, end exclusive.
type Row = [number, number, number];
const presets = ["Last 7 days", "Last 14 days", "Last 30 days", "Last 90 days", "This month", "Last month", "This year", "Last year"];
const dates = new Intl.DateTimeFormat("en", { month: "short", day: "numeric", year: "numeric", timeZone: "UTC" });
function preset(i: number): Range {
  const today = Math.floor(Date.now() / 1000 / day) * day;
  const end = today + day;
  const d = new Date(today * 1000), y = d.getUTCFullYear(), m = d.getUTCMonth();
  const first = (year: number, month: number) => Date.UTC(year, month, 1) / 1000;
  if (i < 4) return { start: end - [7, 14, 30, 90][i] * day, end };
  if (i === 4) return { start: first(y, m), end };
  if (i === 5) return { start: first(y, m - 1), end: first(y, m) };
  if (i === 6) return { start: first(y, 0), end };
  return { start: first(y - 1, 0), end: first(y, 0) };
}
function rangeText(range: Range) {
  const partial = range.start % day !== 0 || range.end % day !== 0;
  const format = (seconds: number) => dates.format(seconds * 1000) +
    (partial ? " " + new Date(seconds * 1000).toISOString().slice(11, 19) : "");
  return format(range.start) + " – " + format(range.end - 1);
}
const inputTime = (s: number) => new Date(s * 1000).toISOString().slice(0, 19);
function parse(v: string) {
  const iso = v.replace(" ", "T");
  const seconds = Date.parse(iso + "Z") / 1000;
  return Number.isFinite(seconds) && inputTime(seconds) === iso ? seconds : NaN;
}
function DateField({ label, value, change }: { label: string; value: string; change: (v: string) => void }) {
  const id = useId();
  const [month, setMonth] = useState<Date | null>(null);
  const days = month ? new Date(Date.UTC(month.getUTCFullYear(), month.getUTCMonth() + 1, 0)).getUTCDate() : 0;
  function navigate(offset: number) {
    if (month) setMonth(new Date(Date.UTC(month.getUTCFullYear(), month.getUTCMonth() + offset, 1)));
  }
  const toggle = useRef<HTMLButtonElement>(null);
  return <div className="usage-date-field">
    <label htmlFor={id}>{label}</label>
    <div className="usage-date-input">
      <input id={id} value={value.replace("T", " ")} placeholder="YYYY-MM-DD HH:mm:ss" required
        autoComplete="off" spellCheck={false} onChange={e => change(e.target.value)} />
      <button type="button" ref={toggle} aria-expanded={!!month} aria-label={label + " calendar"} onClick={() => {
        const selected = Number.isFinite(parse(value)) ? new Date(parse(value) * 1000) : new Date();
        setMonth(month ? null : new Date(Date.UTC(selected.getUTCFullYear(), selected.getUTCMonth(), 1)));
      }}><IconCalendar /></button>
    </div>
    {month && <div className="usage-calendar">
      <header><button type="button" aria-label="Previous month" onClick={() => navigate(-1)}><IconChevronLeft /></button>
        {month.toLocaleDateString("en", { month: "long", year: "numeric", timeZone: "UTC" })}
        <button type="button" aria-label="Next month" onClick={() => navigate(1)}><IconChevronRight /></button></header>
      <div className="usage-days">
        {["Su","Mo","Tu","We","Th","Fr","Sa"].map(d => <small key={d}>{d}</small>)}
        {Array.from({length: days}, (_,i) => {
          const date = month.toISOString().slice(0,8) + String(i+1).padStart(2,"0");
          return <button key={date} type="button" aria-label={date} aria-pressed={value.startsWith(date)}
            style={i === 0 ? {gridColumnStart: month.getUTCDay()+1} : undefined}
            onClick={() => { change(date + "T" + (value.slice(11) || "00:00:00")); setMonth(null); toggle.current?.focus(); }}>{i+1}</button>;
        })}
      </div>
    </div>}
  </div>;
}
function RangePicker({ range, change }: { range: Range; change: (r: Range) => void }) {
  const id = useId(), panel = useRef<HTMLDivElement>(null);
  const [start, setStart] = useState(""), [end, setEnd] = useState("");
  const reset = (r: Range) => { setStart(inputTime(r.start)); setEnd(inputTime(r.end - 1)); };
  const draft = { start: parse(start), end: parse(end) + 1 };
  const span = draft.end - draft.start;
  const latest = preset(0).end;
  const valid = draft.start >= 0 && span > 0 && span <= 366 * day && draft.end <= latest;
  const shift = (direction: number) => {
    const width = range.end - range.start;
    const end = Math.min(latest, range.end + width * direction);
    change({ start: end - width, end });
  };
  return <div className="usage-range">
    <button aria-label="Previous interval" disabled={range.start < range.end - range.start} onClick={() => shift(-1)}><IconChevronLeft /></button>
    <button className="usage-trigger" popoverTarget={id} onClick={() => reset(range)} aria-label="Choose date interval">
      <IconCalendar /><span>{rangeText(range)}</span> <small>UTC</small><IconChevronDown />
    </button>
    <button aria-label="Next interval" disabled={range.end >= latest} onClick={() => shift(1)}><IconChevronRight /></button>
    <div id={id} popover="auto" ref={panel} className="usage-picker" role="dialog" aria-label="Date interval">
      <form onSubmit={e => { e.preventDefault(); if (valid) { change(draft); panel.current?.hidePopover(); } }}>
        <div className="usage-fields">
          <h3>Date interval <small>UTC</small></h3>
          <DateField label="From" value={start} change={setStart} />
          <DateField label="Through" value={end} change={setEnd} />
          {!valid && <small>Choose up to 366 days ending today or earlier.</small>}
          <button className="usage-apply" disabled={!valid}>Apply interval</button>
        </div>
        <div className="usage-presets"><h3>Presets</h3>{presets.map((name,i) => {
          const r = preset(i), selected = draft.start === r.start && draft.end === r.end;
          return <button key={name} type="button" aria-pressed={selected} onClick={() => reset(r)}>{name}{selected && <IconCheck />}</button>;
        })}</div>
      </form>
    </div>
  </div>;
}
function Chart({ title, metric, rows, hover, setHover }: {
  title: string;
  metric: 1 | 2;
  rows: Row[];
  hover: number | null;
  setHover: (index: number | null) => void;
}) {
  const tooltipId = useId();
  const peak = Math.max(1, ...rows.map(r => r[metric]));
  const total = metric === 1 ? rows.reduce((sum,r) => sum + r[1],0) : Math.max(...rows.map(r => r[2]));
  const selected = hover === null ? undefined : rows[Math.min(rows.length-1,hover)];
  return <section className="usage-chart" aria-label={title}>
    <header><h2>{title}</h2><span>{metric === 1 ? "Interval total" : "Daily peak"}</span></header>
    <strong>{total.toLocaleString()}</strong>
    <div className="usage-plot" tabIndex={0} role="group"
      aria-describedby={selected ? tooltipId : undefined}
      style={{columnGap: "min(1px, "+(20/rows.length)+"%)"}}
      onFocus={() => setHover(hover ?? 0)} aria-label={title + " by UTC day. Use arrow keys to inspect."}
      onKeyDown={e => { if (e.key === "Escape") setHover(null);
        if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
        e.preventDefault(); setHover(Math.max(0,Math.min(rows.length-1,(hover ?? 0)+(e.key === "ArrowRight" ? 1 : -1))));
      } }} onBlur={() => setHover(null)} onPointerLeave={() => setHover(null)}
      onPointerMove={e => { const box = e.currentTarget.getBoundingClientRect(); setHover(Math.max(0,Math.min(rows.length-1,Math.floor((e.clientX-box.left)/box.width*rows.length)))); }}>
      <span className="usage-scale">{peak}</span>
      {rows.map((r,i) => <i key={r[0]} data-active={hover===i} style={{height: (r[metric]/peak*100)+"%"}} />)}
      {selected && hover !== null && <div className="usage-tooltip" id={tooltipId} role="tooltip"
        style={{left: "clamp(var(--tip-half), "+((Math.min(hover,rows.length-1)+0.5)/rows.length*100)+"%, calc(100% - var(--tip-half)))", bottom: (selected[metric]/peak*100)+"%"}}>
        <time dateTime={inputTime(selected[0]*day).slice(0,10)}>{dates.format(selected[0]*day*1000)} UTC</time>
        <span>{title} <b>{selected[metric].toLocaleString()}</b></span>
      </div>}
    </div>
    <footer><span>{dates.format(rows[0][0]*day*1000)}</span><span>{dates.format(rows[rows.length-1][0]*day*1000)}</span></footer>
  </section>;
}
export function Usage({ request }: { request: (path: string, init?: RequestInit) => Promise<Response> }) {
  const [hover, setHover] = useState<number | null>(null);
  const [range, change] = useState(() => preset(2));
  const query = useQuery<Row[]>({ queryKey: ["usage",workspace,range.start,range.end],
    queryFn: async ({ signal }) => {
      await authenticate();
      return (await request("/usage?start="+range.start+"&end="+range.end, { signal })).json();
    },
    refetchInterval: range.end > Date.now()/1000 ? 60_000 : false });
  const byDay = new Map(query.data?.map(r => [r[0],r]));
  const first = Math.floor(range.start/day), last = Math.floor((range.end-1)/day);
  const rows = Array.from({length:last-first+1}, (_,i): Row => byDay.get(first+i) ?? [first+i,0,0]);
  return <div className="ws-usage">
    <RangePicker range={range} change={next => { setHover(null); change(next); }} />
    {query.isPending ? <Skeleton label="Loading workspace usage" layout="cards" /> : query.isError ?
      <p role="alert">{query.error.message} <button onClick={() => query.refetch()}>Retry</button></p> :
      <><Chart title="SSH connections" metric={1} rows={rows} hover={hover} setHover={setHover} /><Chart title="Sandboxes accessed" metric={2} rows={rows} hover={hover} setHover={setHover} />
        <details><summary>Daily activity</summary><table><thead><tr><th>UTC day</th><th>SSH connections</th><th>Sandboxes accessed</th></tr></thead>
          <tbody>{rows.slice().reverse().map(r => <tr key={r[0]}><td>{dates.format(r[0]*day*1000)}</td><td>{r[1]}</td><td>{r[2]}</td></tr>)}</tbody></table></details></>}
  </div>;
}
