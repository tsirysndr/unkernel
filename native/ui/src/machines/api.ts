// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { queryOptions } from "@tanstack/react-query";
import { request } from "../shared/client";

export type GuestMetadata = {
  os: string | null;
  distro: string | null;
  cpus: number;
  memory_mib: number | null;
  disks: { name: string; bytes: number | null }[];
};
export type Machine = {
  name: string;
  metadata: GuestMetadata | null;
  id: string;
  parent_id: string | null;
  can_branch: boolean;
  can_open_shell: boolean;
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

export const isActive = (m: Machine) =>
  ["running", "paused", "stopping"].includes(m.state);
