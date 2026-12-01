// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { queryOptions } from "@tanstack/react-query";
import { request } from "../shared/client";

export type Machine = {
  id: number;
  parent_id: number | null;
  can_branch: boolean;
  command: string;
  state: string;
  exit_code: number | null;
};
export const machines = queryOptions({
  queryKey: ["machines"],
  queryFn: async ({ signal }): Promise<Machine[]> =>
    (await request("", { signal })).json(),
  refetchInterval: 1500,
});

export const machineNumber = (n: number) => String(n).padStart(3, "0");
export const isActive = (m: Machine) =>
  ["running", "paused", "stopping"].includes(m.state);
