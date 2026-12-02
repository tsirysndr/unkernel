// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { monitorEvents } from "../../shared/events";
import { sample } from "./model";

export function connect(
  id: string,
  update: (data: ReturnType<typeof sample>) => void,
  fail: (message: string) => void,
) {
  let prev: ReturnType<typeof sample> | undefined,
    last = 0;
  return monitorEvents({
    id,
    receive: ({ lines, time, error }) => {
      if (error) {
        fail(error);
        return;
      }
      if (!lines || last === time) return;
      prev = sample(lines, time, prev);
      last = time;
      update(prev);
    },
  });
}
