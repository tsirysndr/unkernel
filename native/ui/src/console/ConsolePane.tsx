// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useState } from "react";
import { useAtom } from "jotai";
import { useQuery } from "@tanstack/react-query";
import {
  ChevronDown,
  ChevronUp,
  Plus,
  Maximize2,
  Minimize2,
  Terminal,
  X,
} from "lucide-react";
import { machines, isActive } from "../machines/api";
import { paneAtom, addTab, retainTabs } from "./state";
import { GuestConsole } from "./GuestConsole";
import { ShellConsole } from "./ShellConsole";
import { ConsoleDivider } from "./ConsoleDivider";

export function ConsolePane() {
  const [pane, setPane] = useAtom(paneAtom);
  const [height, setHeight] = useState<number>();
  const result = useQuery(machines);

  const inventory = result.data;
  useEffect(() => {
    if (!inventory) return;
    setPane((current) => {
      if (!current) return current;
      const tabs = current.tabs.filter(
        (tab) =>
          tab.machine === null ||
          inventory.some((m) => m.id === tab.machine && isActive(m)),
      );
      return tabs.length === current.tabs.length
        ? current
        : retainTabs(current, tabs);
    });
  }, [inventory, setPane]);
  if (!pane) return null;
  const available = inventory?.filter(isActive) ?? [];
  const shells = available.filter((m) => m.can_open_shell);
  const selectedMachine = pane.tabs.find(
    (t) => t.key === pane.selected,
  )?.machine;
  const newShellMachine =
    shells.find((m) => m.id === selectedMachine) ??
    (shells.length === 1 ? shells[0] : undefined);
  const collapsed = pane.size === "collapsed",
    expanded = pane.size === "expanded";
  return (
    <section
      id="bottom-panel"
      className={"dock " + pane.size + (pane.hidden ? " dock-hidden" : "")}
      style={
        pane.size === "normal" && height !== undefined
          ? { height: height + "%" }
          : undefined
      }
      inert={pane.hidden}
      aria-hidden={pane.hidden}
      aria-label="Console pane"
    >
      {!collapsed && (
        <ConsoleDivider
          resize={(value) => {
            setHeight(value);
            if (expanded) setPane({ ...pane, size: "normal" });
          }}
        />
      )}
      <div className="dockbar">
        <div className="docktitle">
          <Terminal />
          <strong>Console</strong>
          <div className="console-tabs" aria-label="Console tabs">
            {pane.tabs.map((tab, index) => {
              const number =
                pane.tabs
                  .slice(0, index)
                  .filter(
                    (other) =>
                      other.machine === tab.machine &&
                      other.shell === tab.shell,
                  ).length + 1;
              const label =
                tab.machine === null
                  ? "New console"
                  : (inventory?.find((m) => m.id === tab.machine)?.name ??
                      "Console") + (tab.shell ? " · shell" : " · boot");
              const title = label + (number > 1 ? " " + number : "");
              return (
                <span className="console-tab" key={tab.key}>
                  <button
                    aria-pressed={pane.selected === tab.key}
                    onClick={() =>
                      setPane({
                        ...pane,
                        selected: tab.key,
                        size: expanded ? "expanded" : "normal",
                      })
                    }
                  >
                    {title}
                  </button>
                  <button
                    type="button"
                    aria-label={"Close " + title}
                    title={"Close " + title}
                    onClick={() =>
                      setPane(
                        (current) =>
                          current &&
                          retainTabs(
                            current,
                            current.tabs.filter((t) => t.key !== tab.key),
                          ),
                      )
                    }
                  >
                    <X />
                  </button>
                </span>
              );
            })}
          </div>
          <button
            type="button"
            className="add-console-tab"
            aria-label="New console tab"
            title={
              shells.length
                ? "Open an independent guest shell"
                : "Independent shells require a running guest with its console service and vsock."
            }
            disabled={!shells.length}
            onClick={() =>
              setPane((current) =>
                addTab(current, newShellMachine?.id ?? null, true),
              )
            }
          >
            <Plus />
          </button>
        </div>
        <div className="docktools">
          <button
            aria-label={collapsed ? "Show console" : "Collapse console"}
            onClick={() =>
              setPane({ ...pane, size: collapsed ? "normal" : "collapsed" })
            }
          >
            {collapsed ? <ChevronUp /> : <ChevronDown />}
          </button>
          <button
            aria-label={expanded ? "Restore console size" : "Expand console"}
            onClick={() =>
              setPane({ ...pane, size: expanded ? "normal" : "expanded" })
            }
          >
            {expanded ? <Minimize2 /> : <Maximize2 />}
          </button>
        </div>
      </div>
      <div className="console-sessions" hidden={collapsed}>
        {pane.tabs.map((tab) => (
          <div
            key={tab.key}
            className="console-session"
            inert={tab.key !== pane.selected}
            aria-hidden={tab.key !== pane.selected}
          >
            {tab.machine !== null && tab.shell ? (
              <ShellConsole id={tab.machine} />
            ) : tab.machine !== null ? (
              <GuestConsole
                id={tab.machine}
                active={available.some(
                  (m) => m.id === tab.machine && m.state === "running",
                )}
                selected={tab.key === pane.selected}
              />
            ) : available.length ? (
              <label className="console-picker">
                Machine
                <select
                  value=""
                  onChange={(e) => {
                    const machine = Number(e.target.value);
                    setPane(
                      (current) =>
                        current && {
                          ...current,
                          tabs: current.tabs.map((t) =>
                            t.key === tab.key ? { ...t, machine } : t,
                          ),
                        },
                    );
                  }}
                >
                  <option disabled value="">
                    Select a machine
                  </option>
                  {(tab.shell ? shells : available).map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name}
                    </option>
                  ))}
                </select>
              </label>
            ) : (
              <p className="empty">Start a machine to open its console.</p>
            )}
          </div>
        ))}
      </div>
    </section>
  );
}
