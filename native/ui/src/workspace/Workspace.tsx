// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { atom, useAtom } from "jotai";
import { useQuery, useQueryClient, useMutation } from "@tanstack/react-query";
import {
  IconTerminal2,
  IconPlayerPlay,
  IconPlayerStop,
  IconRefresh,
  IconX,
  IconCube,
  IconKey,
  IconList,
  IconSearch,
  IconAdjustmentsHorizontal,
  IconCopy,
  IconCheck,
  IconUser,
  IconFolder,
  IconArrowUpRight,
} from "@tabler/icons-react";
import { ShellConsole } from "../console/ShellConsole";
import "./workspace.css";

type Guest = { key: string; os: string; state: string };
type Operation = "start" | "stop" | "restart";
const selectedAtom = atom<string | null>(null);
const workspace = location.pathname.slice(1);
const api = "/v1/workspaces/" + workspace;
const listKey = ["workspace-guests", workspace];
let authentication: Promise<void> | undefined;

async function request(path: string, init?: RequestInit) {
  const result = await fetch(api + path, { cache: "no-store", ...init });
  if (result.status === 401)
    throw new Error(
      "This session has expired. Run ssh ui@ssh.tsiry-sandratraina.com for a new link.",
    );
  if (result.status === 403)
    throw new Error(
      "The gateway denied this operation. Check your guest quota.",
    );
  if (!result.ok)
    throw new Error(
      "The gateway could not complete the request (" + result.status + ").",
    );
  return result;
}
function authenticate() {
  const key = new URLSearchParams(location.hash.slice(1)).get("key");
  if (key && !authentication) {
    history.replaceState(history.state, "", location.pathname);
    authentication = request("/session", {
      method: "POST",
      headers: { Authorization: "Bearer " + key },
    }).then(() => {});
  }
  return authentication;
}
export function Workspace() {
  const client = useQueryClient();
  const [selected, select] = useAtom(selectedAtom);
  const [terminal, setTerminal] = useState(false);
  const [live, setLive] = useState(false);
  const [confirm, setConfirm] = useState<Operation | null>(null);
  const guests = useQuery<Guest[]>({
    queryKey: listKey,
    queryFn: async () => {
      await authenticate();
      return (await request("/guests")).json();
    },
  });
  const ready = guests.isSuccess;
  useEffect(() => {
    if (!ready) return;
    const events = new EventSource(api + "/events");
    events.addEventListener("guests", (event: MessageEvent<string>) => {
      client.setQueryData(listKey, JSON.parse(event.data));
      setLive(true);
    });
    events.onerror = () => {
      setLive(false);
      void client.invalidateQueries({ queryKey: listKey });
    };
    return () => events.close();
  }, [ready, client]);
  const items = guests.data ?? [];
  const current = items.find((g) => g.key === selected) ?? items[0];
  const running = current?.state === "running";
  const action = useMutation({
    mutationFn: async ({ key, op }: { key: string; op: Operation }) => {
      await request("/guests/" + key + "/" + op, { method: "POST" });
    },
    onSuccess: async () => {
      setConfirm(null);
      await client.invalidateQueries({ queryKey: listKey });
    },
  });
  const [view, setView] = useState<"list" | "terminal" | "access">("list");
  const [search, setSearch] = useState("");
  const [filter, setFilter] = useState("all");
  const [copied, setCopied] = useState("");
  const searchInput = useRef<HTMLInputElement>(null);
  useEffect(() => {
    function focusSearch(e: KeyboardEvent) {
      if (view === "list" && (e.metaKey || e.ctrlKey) && e.key === "k") {
        e.preventDefault();
        searchInput.current?.focus();
      }
    }
    window.addEventListener("keydown", focusSearch);
    return () => window.removeEventListener("keydown", focusSearch);
  }, [view]);
  const visible = items.filter(
    (g) =>
      (filter === "all" || g.state === filter) &&
      (g.os + " " + g.key).toLowerCase().includes(search.toLowerCase()),
  );
  const count = items.filter((g) => g.state === "running").length;
  function open(g: Guest) {
    select(g.key);
    setTerminal(true);
    setView("terminal");
    setConfirm(null);
    action.reset();
  }
  function change(g: Guest, op: Operation) {
    select(g.key);
    action.reset();
    if (op === "start") action.mutate({ key: g.key, op });
    else setConfirm(op);
  }
  async function copy(value: string) {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(value);
    } catch {
      setCopied("");
    }
  }
  function command(value: string) {
    return (
      <div className="ws-command">
        <code>{value}</code>
        <button aria-label={"Copy " + value} onClick={() => void copy(value)}>
          {copied === value ? <IconCheck /> : <IconCopy />}
        </button>
      </div>
    );
  }
  return (
    <div className="guest-workspace min-h-screen">
      <header className="ws-top">
        <a className="ws-brand" href="/">
          <img src="/ui/logo.svg" alt="" />
          unkernel
        </a>
        <span className="ws-divider">/</span>
        <span>
          <IconUser />
          Personal workspace
        </span>
        <span className="ws-divider">/</span>
        <span className="ws-crumb">
          <IconFolder />
          Sandbox
        </span>
        <button
          className="ws-jump"
          onClick={() => {
            setView("list");
            requestAnimationFrame(() => searchInput.current?.focus());
          }}
        >
          <IconSearch />
          Find guest<kbd>⌘ K</kbd>
        </button>
      </header>
      <aside className="ws-nav">
        <div className="ws-navlabel">Workspace</div>
        <button
          aria-current={view !== "access" ? "page" : undefined}
          onClick={() => setView("list")}
        >
          <IconCube />
          Guests
        </button>
        <button
          aria-current={view === "access" ? "page" : undefined}
          onClick={() => setView("access")}
        >
          <IconKey />
          SSH access
        </button>
        <a href="https://unkernel.dev">
          <IconArrowUpRight />
          unkernel.dev
        </a>
      </aside>
      <main className="ws-main">
        <div className="ws-heading">
          <h1>{view === "access" ? "SSH access" : "Guests"}</h1>
          <div className="ws-counter">
            <span className={live ? "ws-live on" : "ws-live"}>
              <i />
              {live ? "Live" : ready ? "Reconnecting" : "Connecting"}
            </span>
            <strong>{count}</strong> running
          </div>
        </div>
        {view !== "access" && (
          <div className="ws-tabs">
            <button
              aria-pressed={view === "list"}
              onClick={() => setView("list")}
            >
              <IconList />
              List
            </button>
            <button
              aria-pressed={view === "terminal"}
              onClick={() => setView("terminal")}
            >
              <IconTerminal2 />
              Terminal
            </button>
          </div>
        )}
        {guests.error && (
          <p className="ws-error" role="alert">
            {guests.error.message}
          </p>
        )}
        {guests.isPending && (
          <p className="ws-note" role="status">
            Loading your guests…
          </p>
        )}
        {view === "access" && (
          <section className="ws-guide">
            <div>
              <IconKey size={30} />
              <h2>Connect with SSH</h2>
              <p>Use the same SSH key to return to your guests.</p>
            </div>
            <div>
              <label>Open your dashboard</label>
              {command("ssh ui@ssh.tsiry-sandratraina.com")}
              <label>Connect to a guest</label>
              {command(
                "ssh " +
                  (current?.os ?? "alpine") +
                  "@ssh.tsiry-sandratraina.com",
              )}
            </div>
          </section>
        )}
        {view === "list" && (
          <>
            <div className="ws-tools">
              <label className="ws-search">
                <IconSearch />
                <input
                  aria-label="Search guests"
                  placeholder="Search by guest or reference"
                  ref={searchInput}
                  value={search}
                  onChange={(e) => setSearch(e.target.value)}
                />
              </label>
              <label className="ws-filter">
                <IconAdjustmentsHorizontal />
                <select
                  aria-label="Filter by state"
                  value={filter}
                  onChange={(e) => setFilter(e.target.value)}
                >
                  <option value="all">All states</option>
                  {Array.from(new Set(items.map((g) => g.state)))
                    .sort()
                    .map((v) => (
                      <option key={v}>{v}</option>
                    ))}
                </select>
              </label>
              <span>
                {visible.length} {visible.length === 1 ? "guest" : "guests"}
              </span>
            </div>
            <div className="ws-scroll">
              <table className="ws-table">
                <thead>
                  <tr>
                    <th>Guest</th>
                    <th>Status</th>
                    <th>Reference</th>
                    <th>Actions</th>
                  </tr>
                </thead>
                <tbody>
                  {visible.map((g) => (
                    <tr key={g.key}>
                      <td>
                        <IconCube />
                        {g.os}
                      </td>
                      <td>
                        <span
                          className={
                            "ws-state " + (g.state === "running" ? "on" : "")
                          }
                        >
                          <i />
                          {g.state}
                        </span>
                      </td>
                      <td>
                        <code>{g.key.slice(0, 12)}</code>
                      </td>
                      <td>
                        <div className="ws-actions">
                          {g.state === "running" ? (
                            <>
                              <button
                                className="primary"
                                onClick={() => open(g)}
                              >
                                <IconTerminal2 />
                                Open terminal
                              </button>
                              <button
                                title={"Restart " + g.os}
                                aria-label={"Restart " + g.os}
                                disabled={action.isPending}
                                onClick={() => change(g, "restart")}
                              >
                                <IconRefresh />
                              </button>
                              <button
                                title={"Stop " + g.os}
                                aria-label={"Stop " + g.os}
                                disabled={action.isPending}
                                onClick={() => change(g, "stop")}
                              >
                                <IconPlayerStop />
                              </button>
                            </>
                          ) : (
                            <button
                              disabled={
                                action.isPending ||
                                ["stopping", "unavailable"].includes(g.state)
                              }
                              onClick={() => change(g, "start")}
                            >
                              <IconPlayerPlay />
                              Start
                            </button>
                          )}
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            {ready && !items.length && (
              <section className="ws-guide">
                <div>
                  <IconCube size={32} />
                  <h2>No guests yet</h2>
                  <p>
                    Connect with your SSH key to create your first guest. It
                    will appear here when it starts.
                  </p>
                </div>
                <div>
                  <label>Create an Alpine guest</label>
                  {command("ssh alpine@ssh.tsiry-sandratraina.com")}
                </div>
              </section>
            )}
            {ready && items.length > 0 && !visible.length && (
              <p className="ws-note">No guests match your search.</p>
            )}
          </>
        )}
        {confirm && current && (
          <div
            className="ws-confirm"
            role="alertdialog"
            aria-label={confirm + " guest"}
          >
            <p>
              {confirm === "stop" ? "Stop" : "Restart"} {current.os}? Active
              sessions will disconnect.
            </p>
            <button
              disabled={action.isPending}
              onClick={() => action.mutate({ key: current.key, op: confirm })}
            >
              Confirm {confirm}
            </button>{" "}
            <button onClick={() => setConfirm(null)}>Cancel</button>
          </div>
        )}
        {action.error && (
          <p className="ws-error" role="alert">
            {action.error.message}
          </p>
        )}
        {view === "terminal" && (
          <section className="ws-term">
            <div className="ws-termbar">
              <span>
                <IconTerminal2 />
                {current?.os ?? "Guest terminal"}
              </span>
              <button
                aria-label="Close terminal"
                onClick={() => {
                  setTerminal(false);
                  setView("list");
                }}
              >
                <IconX />
              </button>
            </div>
            {current && terminal && running ? (
              <ShellConsole
                key={current.key}
                id={current.key}
                endpoint={api + "/guests/" + current.key + "/terminal"}
              />
            ) : (
              <div className="ws-note">
                {current && running ? (
                  <button onClick={() => open(current)}>Open terminal</button>
                ) : (
                  "Select a running guest to open its terminal."
                )}
              </div>
            )}
          </section>
        )}
      </main>
      <footer className="ws-footer">
        <span>
          <IconTerminal2 />
          workspace /{" "}
          {view === "access" ? "ssh" : view === "list" ? "guests" : "terminal"}
        </span>
        <span>
          <i className={live ? "on" : ""} />
          {live ? "Event stream connected" : "Event stream offline"}
        </span>
      </footer>
    </div>
  );
}
