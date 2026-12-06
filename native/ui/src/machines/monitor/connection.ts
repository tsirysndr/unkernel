// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { monitorEvents } from "../../shared/events";
import { sample } from "./model";

export function connect(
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
