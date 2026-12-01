// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Link } from "@tanstack/react-router";
import { useQuery } from "@tanstack/react-query";
import { Cable, Cpu, Keyboard, Layers3, LogOut, Plus } from "lucide-react";
import { machines, machineNumber } from "../machines/api";

export function Sidebar({
  close,
  connected,
  help,
  logout,
}: {
  close: () => void;
  connected: boolean;
  help: () => void;
  logout: () => void;
}) {
  const result = useQuery({ ...machines, enabled: connected });
  return (
    <aside id="left-panel" className="sidebar">
      <div className="sidebody" id="sidebody">
        <nav aria-label="Workspace navigation">
          <div className="navlabel">Workspace</div>
          {connected ? (
            <>
              <Link to="/" activeOptions={{ exact: true }} onClick={close}>
                <Layers3 />
                Machines
              </Link>
              <Link to="/new" onClick={close}>
                <Plus />
                New machine
              </Link>
              {!!result.data?.length && (
                <>
                  <div className="navlabel guests">Guests</div>
                  {result.data.map((m) => (
                    <Link
                      key={m.id}
                      to="/machines/$id"
                      params={{ id: String(m.id) }}
                      onClick={close}
                    >
                      <Cpu />
                      machine-{machineNumber(m.id)}
                      <i
                        className={"navstate " + m.state}
                        aria-label={m.state}
                      />
                    </Link>
                  ))}
                </>
              )}
            </>
          ) : (
            <Link to="/" onClick={close}>
              <Cable />
              Host access
            </Link>
          )}
        </nav>
        <div className="sidefoot">
          <button
            onClick={() => {
              close();
              help();
            }}
          >
            <Keyboard />
            Shortcuts<kbd>?</kbd>
          </button>
          {connected && (
            <button
              onClick={() => {
                close();
                logout();
              }}
            >
              <LogOut />
              Disconnect
            </button>
          )}
        </div>
      </div>
    </aside>
  );
}
