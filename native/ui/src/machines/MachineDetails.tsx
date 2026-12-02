// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import {
  machineShortcuts,
  shortcutLabel,
  displayShortcut,
  useShortcuts,
  type MachineAction,
} from "../app/shortcuts";
import { Skeleton } from "../shared/Skeleton";
import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { useMutation, useQuery } from "@tanstack/react-query";
import { primeMonitor } from "../shared/events";
import { queries, request } from "../shared/client";
import { useSetAtom } from "jotai";
import { openConsoleAtom } from "../console/state";
import {
  Activity,
  Camera,
  GitBranch,
  Pause,
  Play,
  RotateCcw,
  Square,
  Terminal,
  Trash2,
} from "lucide-react";
import { isActive, type Machine, machines } from "./api";
import { MachineBadge } from "./components/MachineBadge";
import { useBranchMachine } from "./useBranchMachine";
import { MachineDiagram } from "./components/MachineDiagram";
import { DefinitionJson } from "./components/DefinitionJson";
import { MachineEditor } from "./components/MachineEditor";
import { MachineMonitor } from "./monitor/MachineMonitor";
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
  const [monitor, setMonitor] = useState(false);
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
      ) {
        openConsole(id);
      }
      if (op === "delete") await navigate({ to: "/" });
    },
  });
  const branch = useBranchMachine();
  const m = info.data?.find((m) => m.id === id);
  const ready = !!m?.can_open_shell;
  useEffect(() => {
    if (ready) return primeMonitor(id);
  }, [id, ready]);
  const live = !!m && isActive(m);
  useEffect(() => {
    if (live) openConsole(id);
    else setMonitor(false);
  }, [id, live, openConsole]);
  const running = m?.state === "running",
    paused = m?.state === "paused",
    stopped = !!m && !live;
  const ops: (
    | "start"
    | "pause"
    | "resume"
    | "restart"
    | "stop"
    | "checkpoint"
  )[] = stopped
    ? ["start"]
    : !m || m.state === "stopping"
      ? []
      : [
          paused ? "resume" : "pause",
          "restart",
          "stop",
          ...(running ? ["checkpoint" as const] : []),
        ];

  const shortcuts: Record<string, () => void> = {};
  function bind(key: MachineAction, run: () => void) {
    shortcuts["Alt+Key" + machineShortcuts[key][0]] = run;
  }
  if (m && !deleting && !editing) {
    if (!action.isPending) {
      for (const op of ops)
        bind(op === "resume" ? "pause" : op, () => action.mutate(op));
    }
    if (running && ready) bind("monitor", () => setMonitor(true));
    if (m.can_branch && !branch.isPending)
      bind("branch", () => branch.mutate(m.id));
    if (live) bind("console", () => openConsole(m.id));
  }
  useShortcuts(shortcuts);
  if (!m) {
    return (
      <div className="page">
        <InventoryLink />
        {info.isPending || (resolved.isFetching && !resolved.data) ? (
          <Skeleton label="Loading machine" layout="cards" />
        ) : (
          <p>
            {info.error?.message ??
              resolved.error?.message ??
              "Machine not found."}
          </p>
        )}
      </div>
    );
  }
  const branchAction = (source: Machine) =>
    (source.can_branch ||
      (branch.isPending && branch.variables === source.id)) && (
      <button
        className="diagram-branch"
        type="button"
        aria-keyshortcuts={
          source.id === id ? shortcutLabel("branch") : undefined
        }
        aria-label={"Branch " + source.name}
        title={
          (source.state === "created"
            ? "Create a branch from this checkpoint"
            : "Create a branch from the current RAM and disk state") +
          (source.id === id
            ? " (" + displayShortcut(shortcutLabel("branch")) + ")"
            : "")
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
              aria-keyshortcuts={shortcutLabel(op === "resume" ? "pause" : op)}
              title={
                op +
                " (" +
                displayShortcut(shortcutLabel(op === "resume" ? "pause" : op)) +
                ")"
              }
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
        <button
          aria-keyshortcuts={shortcutLabel("monitor")}
          title={"Monitor (" + displayShortcut(shortcutLabel("monitor")) + ")"}
          className="ml-auto shrink-0"
          disabled={!running || !m.can_open_shell}
          onClick={() => setMonitor(true)}
        >
          <Activity /> Monitor
        </button>
      </div>
      {monitor && running && (
        <MachineMonitor machine={m} close={() => setMonitor(false)} />
      )}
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
            <button
              aria-keyshortcuts={shortcutLabel("console")}
              title={
                "Open console (" +
                displayShortcut(shortcutLabel("console")) +
                ")"
              }
              disabled={stopped}
              onClick={() => openConsole(m.id)}
            >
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
      ) : config.isPending ? (
        <Skeleton label="Loading machine definition" />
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
