// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useMutation } from "@tanstack/react-query";
import { queries, request } from "../shared/client";
import { machines, type Machine } from "./api";

export function useBranchMachine() {
  return useMutation({
    mutationFn: async (sourceId: string) =>
      (await (
        await request("/" + sourceId + "/branch", { method: "POST" })
      ).json()) as Machine,
    onSuccess: () => queries.invalidateQueries({ queryKey: machines.queryKey }),
  });
}
