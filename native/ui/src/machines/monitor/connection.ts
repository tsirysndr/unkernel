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
  latest?: ReturnType<typeof sample>;
  stop: () => void;
  timer?: ReturnType<typeof setTimeout>;
};

let warm: WarmMonitor | undefined;

export function cancelWarmMonitor() {
  if (!warm) return;
  clearTimeout(warm.timer);
  warm.stop();
  warm = undefined;
}

export function warmMonitor(id: string, endpoint: string) {
  if (warm?.id === id && warm.endpoint === endpoint) return;
  cancelWarmMonitor();
  const entry: WarmMonitor = { id, endpoint, stop: () => {} };
  warm = entry;
  entry.stop = subscribe(id, data => {
    entry.latest = data;
    entry.update?.(data);
  }, message => {
    if (entry.fail) entry.fail(message);
    else if (warm === entry) cancelWarmMonitor();
  }, endpoint);
  entry.timer = setTimeout(cancelWarmMonitor, 30_000);
}

export function connect(id: string, update: Update, fail: Failure, endpoint?: string) {
  if (warm && warm.id === id && warm.endpoint === endpoint) {
    const entry = warm;
    warm = undefined;
    clearTimeout(entry.timer);
    entry.update = update;
    entry.fail = fail;
    if (entry.latest) update(entry.latest);
    return entry.stop;
  }
  cancelWarmMonitor();
  return subscribe(id, update, fail, endpoint);
}
