// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useState } from "react";
import { useAtom, useSetAtom } from "jotai";
import { useQuery } from "@tanstack/react-query";
import {
  ChevronDown,
  ChevronUp,
  Maximize2,
  Minimize2,
  Terminal,
  X,
} from "lucide-react";
import { machines, machineNumber, isActive } from "../machines/api";
import { paneAtom, openConsoleAtom, retainTabs } from "./state";
import { GuestConsole } from "./GuestConsole";
import { ConsoleDivider } from "./ConsoleDivider";

export function ConsolePane() {
  const [pane, setPane] = useAtom(paneAtom);
  const [height, setHeight] = useState<number>();
  const result = useQuery(machines);
  const openConsole = useSetAtom(openConsoleAtom);
  const inventory = result.data;
  useEffect(() => {
    if (!inventory) return;
    setPane((current) => {
      if (!current) return current;
      const tabs = current.tabs.filter((id) =>
        inventory.some((m) => m.id === id && isActive(m)),
      );
      return tabs.length === current.tabs.length
        ? current
        : retainTabs(current, tabs);
    });
  }, [inventory, setPane]);
  if (!pane) return null;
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
            {pane.tabs.map((id) => (
              <button
                key={id}
                aria-pressed={pane.id === id}
                onClick={() => openConsole(id)}
              >
                machine-{machineNumber(id)}
              </button>
            ))}
          </div>
        </div>
        <div className="docktools">
          {inventory?.some((m) => isActive(m) && !pane.tabs.includes(m.id)) && (
            <select
              value=""
              aria-label="Add machine console"
              onChange={(e) => openConsole(Number(e.target.value))}
            >
              <option value="" disabled>
                + Console
              </option>
              {inventory
                .filter((m) => isActive(m) && !pane.tabs.includes(m.id))
                .map((m) => (
                  <option key={m.id} value={m.id}>
                    machine-{machineNumber(m.id)}
                  </option>
                ))}
            </select>
          )}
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
          <button
            aria-label="Close console tab"
            onClick={() =>
              setPane(
                retainTabs(
                  pane,
                  pane.tabs.filter((id) => id !== pane.id),
                ),
              )
            }
          >
            <X />
          </button>
        </div>
      </div>
      <div className="console-sessions" hidden={collapsed}>
        {pane.tabs.map((id) => (
          <div
            key={id}
            className="console-session"
            inert={id !== pane.id}
            aria-hidden={id !== pane.id}
          >
            <GuestConsole
              id={id}
              active={
                inventory?.some((m) => m.id === id && m.state === "running") ??
                false
              }
              selected={id === pane.id}
            />
          </div>
        ))}
        {!pane.tabs.length && (
          <p className="empty">Start a machine to open its console.</p>
        )}
      </div>
    </section>
  );
}
