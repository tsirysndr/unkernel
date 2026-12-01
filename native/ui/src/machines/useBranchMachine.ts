// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useMutation } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { queries, request } from "../shared/client";
import { machines, type Machine } from "./api";

export function useBranchMachine() {
  const navigate = useNavigate();
  return useMutation({
    mutationFn: async (sourceId: number) =>
      (await (
        await request("/" + sourceId + "/branch", { method: "POST" })
      ).json()) as Machine,
    onSuccess: async (child) => {
      await queries.invalidateQueries({ queryKey: machines.queryKey });
      await navigate({ to: "/machines/$id", params: { id: String(child.id) } });
    },
  });
}
