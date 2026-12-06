// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { monitorEvents } from "../../shared/events";
import { sample } from "./model";

function subscribe(
  id: string,
  update: (data: ReturnType<typeof sample>) => void,
  fail: (message: string) => void,
  endpoint?: string,
) {
  let prev: ReturnType<typeof sample> | undefined,
    last = 0;
  const receive: Parameters<typeof monitorEvents>[0]["receive"] = ({ lines, time, error }) => {
    if (error) {
      fail(error);
      return;
    }
    if (!lines || last === time) return;
    prev = sample(lines, time, prev);
    last = time;
    update(prev);
  };
  if (!endpoint) return monitorEvents({ id, receive });
  const events = new EventSource(endpoint);
  events.addEventListener("monitor", (event: MessageEvent<string>) => receive(JSON.parse(event.data)));
  events.onerror = () => fail("Guest monitor disconnected. Reconnecting…");
  return () => events.close();
}

type Update = Parameters<typeof subscribe>[1];
type Failure = Parameters<typeof subscribe>[2];
type WarmMonitor = {
  id: string;
  endpoint: string;
  update?: Update;
  fail?: Failure;
  stop: () => void;
  timer?: ReturnType<typeof setTimeout>;
};

// Prepare at most the first running row and one slow guest or hovered row.
const warm = new Map<string, WarmMonitor>();
const recent = new Map<string, { id: string; data: ReturnType<typeof sample> }>();

function discard(entry: WarmMonitor) {
  clearTimeout(entry.timer);
  entry.stop();
  warm.delete(entry.endpoint);
}

export function cancelWarmMonitor() {
  for (const entry of warm.values()) discard(entry);
  recent.clear();
}

export function forgetMonitor(endpoint: string) {
  const entry = warm.get(endpoint);
  if (entry) discard(entry);
  recent.delete(endpoint);
}

export function warmMonitor(id: string, endpoint: string, snapshotOnly = false) {
  const previous = warm.get(endpoint);
  if (previous?.id === id) return;
  if (previous) discard(previous);
  const cached = recent.get(endpoint);
  if (cached?.id === id && Date.now() - cached.data.now < 15_000) return;
  if (warm.size >= 2) discard(warm.values().next().value!);
  const entry: WarmMonitor = { id, endpoint, stop: () => {} };
  warm.set(endpoint, entry);
  entry.stop = subscribe(id, data => {
    recent.set(endpoint, { id, data });
    entry.update?.(data);
    if (snapshotOnly && warm.get(endpoint) === entry) discard(entry);
  }, message => {
    entry.fail?.(message);
  }, endpoint);
  entry.timer = setTimeout(() => discard(entry), 45_000);
}

export function connect(id: string, update: Update, fail: Failure, endpoint?: string) {
  if (!endpoint) return subscribe(id, update, fail);
  const cached = recent.get(endpoint);
  if (cached?.id === id && Date.now() - cached.data.now < 120_000) update(cached.data);
  const entry = warm.get(endpoint);
  if (entry && entry.id === id) {
    warm.delete(endpoint);
    clearTimeout(entry.timer);
    entry.update = update;
    entry.fail = fail;
    return entry.stop;
  }
  if (entry) discard(entry);
  return subscribe(id, data => {
    recent.set(endpoint, { id, data });
    update(data);
  }, fail, endpoint);
}
