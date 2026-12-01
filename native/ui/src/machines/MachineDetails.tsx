// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { useMutation, useQuery } from "@tanstack/react-query";
import { queries, request } from "../shared/client";
import { useSetAtom } from "jotai";
import { openConsoleAtom } from "../console/state";
import {
  Camera,
  GitBranch,
  Pause,
  Play,
  RotateCcw,
  Square,
  Terminal,
  Trash2,
} from "lucide-react";
import { machines, isActive, type Machine } from "./api";
import { MachineBadge } from "./components/MachineBadge";
import { useBranchMachine } from "./useBranchMachine";
import { MachineDiagram } from "./components/MachineDiagram";
import { DefinitionJson } from "./components/DefinitionJson";
import { MachineEditor } from "./components/MachineEditor";
import { InventoryLink } from "./components/InventoryLink";

export function MachineDetails({ id: selector }: { id: string }) {
  const resolved = useQuery({
    queryKey: ["machine-id", selector],
    enabled: !/^[0-9a-f]{64}$/.test(selector),
    queryFn: async ({ signal }): Promise<Machine> =>
      (await request("/" + encodeURIComponent(selector), { signal })).json(),
  });
  const id = resolved.data?.id ?? selector;
  const navigate = useNavigate();
  const openConsole = useSetAtom(openConsoleAtom);
  const [section, setSection] = useState<"overview" | "definition">("overview");
  const [editing, setEditing] = useState(false),
    [deleting, setDeleting] = useState(false);
  const info = useQuery(machines);
  const config = useQuery({
    queryKey: ["config", id],
    queryFn: async ({ signal }) =>
      (await request("/" + id + "/config", { signal })).json(),
  });
  const action = useMutation({
    mutationFn: async (op: string) => {
      await request("/" + id + (op === "delete" ? "" : "/" + op), {
        method: op === "delete" ? "DELETE" : "POST",
      });
      return op;
    },
    onSuccess: async (op) => {
      await queries.invalidateQueries({ queryKey: machines.queryKey });
      if (
        (op === "start" || op === "restart") &&
        queries
          .getQueryData(machines.queryKey)
          ?.some((m) => m.id === id && isActive(m))
      )
        openConsole(id);
      if (op === "delete") await navigate({ to: "/" });
    },
  });
  const branch = useBranchMachine();
  const m = info.data?.find((m) => m.id === id);
  const live = !!m && isActive(m);
  useEffect(() => {
    if (live) openConsole(id);
  }, [id, live, openConsole]);
  if (!m)
    return (
      <div className="page">
        <InventoryLink />
        <p>
          {info.error?.message ??
            (info.isPending ? "Loading…" : "Machine not found.")}
        </p>
      </div>
    );
  const running = m.state === "running",
    paused = m.state === "paused",
    stopped = !isActive(m);
  const ops = stopped
    ? ["start"]
    : m.state === "stopping"
      ? []
      : [
          paused ? "resume" : "pause",
          "restart",
          "stop",
          ...(running ? ["checkpoint"] : []),
        ];
  const branchAction = (source: Machine) =>
    (source.can_branch ||
      (branch.isPending && branch.variables === source.id)) && (
      <button
        className="diagram-branch"
        type="button"
        aria-label={"Branch " + source.name}
        title={
          source.state === "created"
            ? "Create a branch from this checkpoint"
            : "Create a branch from the current RAM and disk state"
        }
        disabled={branch.isPending}
        onClick={() => branch.mutate(source.id)}
      >
        <GitBranch aria-hidden="true" />{" "}
        {branch.isPending && branch.variables === source.id
          ? "Branching…"
          : "Branch"}
      </button>
    );
  return (
    <div className="page">
      <InventoryLink />
      <div className="heading">
        <h1>{m.name}</h1>
        <MachineBadge state={m.state} />
      </div>
      <nav className="resource-tabs" aria-label="Machine sections">
        <button
          aria-pressed={section === "overview"}
          onClick={() => setSection("overview")}
        >
          Overview
        </button>
        <button
          aria-pressed={section === "definition"}
          onClick={() => setSection("definition")}
        >
          Definition
        </button>
      </nav>
      <div className="toolbar">
        <div className="flex flex-wrap gap-2">
          {ops.map((op) => (
            <button
              key={op}
              className={op === "start" ? "primary" : ""}
              disabled={action.isPending}
              onClick={() => action.mutate(op)}
            >
              {op === "start" || op === "resume" ? (
                <Play />
              ) : op === "pause" ? (
                <Pause />
              ) : op === "restart" ? (
                <RotateCcw />
              ) : op === "stop" ? (
                <Square />
              ) : (
                <Camera />
              )}{" "}
              {op}
            </button>
          ))}
          {section === "definition" && branchAction(m)}
          {stopped && (
            <button onClick={() => setDeleting(true)}>
              <Trash2 />
              Delete
            </button>
          )}
        </div>
      </div>
      {deleting && (
        <div className="confirm">
          Delete this machine definition?{" "}
          <button
            disabled={action.isPending}
            onClick={() => action.mutate("delete")}
          >
            Confirm delete
          </button>{" "}
          <button onClick={() => setDeleting(false)}>Cancel</button>
        </div>
      )}
      {branch.error && <p role="alert">{branch.error.message}</p>}
      {action.error && <p role="alert">{action.error.message}</p>}
      {section === "overview" ? (
        <section className="overview-panel">
          <div className="panelbar">
            <h2>Execution environment</h2>
            <button disabled={stopped} onClick={() => openConsole(m.id)}>
              <Terminal />
              Open console
            </button>
          </div>
          <MachineDiagram
            machine={m}
            inventory={info.data ?? []}
            branchAction={branchAction}
          />
          <dl className="runtime-facts">
            <div>
              <dt>Command</dt>
              <dd>{m.command}</dd>
            </div>
            <div>
              <dt>State</dt>
              <dd>{m.state}</dd>
            </div>
            <div>
              <dt>Exit code</dt>
              <dd>{m.exit_code ?? "—"}</dd>
            </div>
          </dl>
        </section>
      ) : config.error ? (
        <p role="alert">{config.error.message}</p>
      ) : (
        config.data &&
        (editing && stopped ? (
          <MachineEditor
            id={id}
            value={JSON.stringify(config.data, null, 2)}
            close={() => setEditing(false)}
          />
        ) : (
          <div className="panel">
            <div className="panelbar">
              <span>Saved definition</span>
              {stopped && (
                <button onClick={() => setEditing(true)}>
                  Edit definition
                </button>
              )}
            </div>
            <DefinitionJson initial={JSON.stringify(config.data, null, 2)} />
          </div>
        ))
      )}
    </div>
  );
}
