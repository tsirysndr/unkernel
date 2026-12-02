// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { Link, Outlet, useNavigate } from "@tanstack/react-router";
import { useAtom, useAtomValue } from "jotai";
import { PanelBottom, PanelLeft, X } from "lucide-react";
import { disconnect, tokenAtom } from "../shared/client";
import { Connect } from "../access/Connect";
import { ConsolePane } from "../console/ConsolePane";
import { addTab, paneAtom } from "../console/state";
import { queries } from "../shared/client";
import { isActive, machines } from "../machines/api";
import { Sidebar } from "./Sidebar";
import { StatusLine } from "./StatusLine";
import { displayShortcut, machineShortcuts, useShortcuts } from "./shortcuts";
import "./workspace.css";

import { inventoryEvents } from "../shared/events";

export function Shell() {
  const token = useAtomValue(tokenAtom),
    connected = !!token,
    navigate = useNavigate();
  useEffect(() => inventoryEvents(token), [token]);
  const [pane, setPane] = useAtom(paneAtom);
  const [sidebar, setSidebar] = useState(
    () => !matchMedia("(max-width: 760px)").matches,
  );
  useEffect(() => {
    const narrow = matchMedia("(max-width: 760px)");
    const resize = () => setSidebar(!narrow.matches);
    narrow.addEventListener("change", resize);
    return () => narrow.removeEventListener("change", resize);
  }, []);
  const bottom =
    connected && !!pane && !pane.hidden && pane.size !== "collapsed";
  function toggleBottom() {
    if (bottom && pane) setPane({ ...pane, hidden: true });
    else if (pane) {
      setPane({
        ...pane,
        hidden: false,
        size: pane.size === "expanded" ? "expanded" : "normal",
      });
    } else {
      const id =
        queries.getQueryData(machines.queryKey)?.find(isActive)?.id ?? null;
      setPane(addTab(null, id));
    }
  }
  const dialog = useRef<HTMLDialogElement>(null);
  const help = () => dialog.current?.showModal();
  useShortcuts({
    "?": help,
    ...(connected
      ? {
          "Alt+Digit1": () => void navigate({ to: "/" }),
          "Alt+KeyN": () => void navigate({ to: "/new" }),
          "Alt+Backquote": toggleBottom,
        }
      : {}),
  });
  return (
    <div
      className={"shell " + (sidebar ? "sidebar-visible" : "sidebar-hidden")}
    >
      <header className="layoutbar">
        <Link className="brand" to="/">
          unkernel <span className="brand-control">control</span>
        </Link>
        <div role="group" aria-label="Panel layout">
          <button
            aria-controls="left-panel"
            aria-pressed={sidebar}
            aria-label="Toggle left sidebar"
            title="Toggle left sidebar"
            onClick={() => setSidebar(!sidebar)}
          >
            <PanelLeft />
          </button>
          <button
            aria-controls="bottom-panel"
            aria-pressed={bottom}
            aria-label="Toggle bottom panel"
            title={"Toggle bottom panel (" + displayShortcut("Alt+`") + ")"}
            disabled={!connected}
            onClick={toggleBottom}
          >
            <PanelBottom />
          </button>
        </div>
      </header>
      {sidebar && (
        <Sidebar
          close={() => {
            if (matchMedia("(max-width: 760px)").matches) setSidebar(false);
          }}
          connected={connected}
          help={help}
          logout={() => {
            setPane(null);
            disconnect();
          }}
        />
      )}
      <div className="workspace">
        <main className="content">
          <div className="frame">{connected ? <Outlet /> : <Connect />}</div>
        </main>
        {connected && <ConsolePane />}
      </div>
      <StatusLine connected={connected} />
      <dialog
        className="shortcut-dialog"
        ref={dialog}
        aria-labelledby="shortcut-title"
      >
        <div className="panelbar">
          <h2 id="shortcut-title">Keyboard shortcuts</h2>
          <button
            aria-label="Close shortcuts"
            onClick={() => dialog.current?.close()}
          >
            <X />
          </button>
        </div>
        <div className="shortcut-columns">
          <section>
            <h3>Workspace</h3>
            <dl>
              {[
                ["?", "Shortcut guide"],
                ["Alt+1", "Machine inventory"],
                ["Alt+N", "New machine"],
                ["/", "Filter inventory"],
                ["Alt+`", "Toggle bottom pane"],
                ["Esc", "Close guide"],
              ].map(([key, label]) => (
                <div key={key}>
                  <dt>{label}</dt>
                  <dd>
                    <kbd>{displayShortcut(key)}</kbd>
                  </dd>
                </div>
              ))}
            </dl>
          </section>
          <section>
            <h3>Machine details</h3>
            <dl>
              {Object.entries(machineShortcuts).map(
                ([action, [key, label]]) => (
                  <div key={action}>
                    <dt>{label}</dt>
                    <dd>
                      <kbd>{displayShortcut("Alt+" + key)}</kbd>
                    </dd>
                  </div>
                ),
              )}
            </dl>
          </section>
        </div>
      </dialog>
    </div>
  );
}
