// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { type ReactNode, useCallback, useEffect, useId, useRef, useState } from "react";
import { CheckpointShares, incomingForkLink, rememberWorkspace } from "./CheckpointShares";
import { atom, useAtom } from "jotai";
import { useQuery, useQueryClient, useMutation } from "@tanstack/react-query";
import {
  IconTerminal2,
  IconLoader2,
  IconGitBranch,
  IconLink,
  IconDotsVertical,
  IconChartBar,
  IconServer,
  IconDatabase,
  IconTrash,
  IconChevronLeft,
  IconChevronRight,
  IconPlus,
  IconActivity,
  IconMaximize,
  IconMinimize,
  IconPlayerPlay,
  IconPlayerStop,
  IconRefresh,
  IconX,
  IconCube,
  IconKey,
  IconCode,
  IconLayoutSidebar,
  IconLayoutBottombar,
  IconSearch,
  IconAdjustmentsHorizontal,
  IconCopy,
  IconFingerprint,
  IconCheck,
  IconUser,
  IconFolder,
  IconArrowUpRight,
} from "@tabler/icons-react";
import { Skeleton } from "../shared/Skeleton";
import { cancelWarmMonitor, forgetMonitor, warmMonitor } from "../machines/monitor/connection";
import { MachineMonitor } from "../machines/monitor/MachineMonitor";
import { ShellProbe } from "./ShellProbe";
import { Disks } from "./Disks";
import { PrivateWorkers } from "./PrivateWorkers";
import { ApiKeys } from "./ApiKeys";
import { Usage } from "./Usage";
import { GuestLogo } from "./GuestLogo";
import { ShellConsole } from "../console/ShellConsole";
import { api, authenticate, refreshSession, workspace, workspaceFetch } from "./session";
import "./workspace.css";

type Guest = {
  instance?: string;
  parent_id?: string;
  sdk_name?: string;
  ssh_login?: string;
  network?: { hostname: string; ip: string };
  disk_node?: string;
  can_branch?: boolean;
  can_share?: boolean;
  name?: string;
  key: string;
  os: string;
  state: string;
  cpus?: number | null;
  memory_mib?: number | null;
  disk_bytes?: number | null;
};
function capacity(bytes: number | null | undefined) {
  if (bytes == null) return "—";
  if (bytes === 0) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  const index = Math.min(Math.floor(Math.log2(bytes) / 10), units.length - 1);
  return (bytes / 1024 ** index).toLocaleString(undefined, { maximumFractionDigits: 1 }) + " " + units[index];
}
type Operation = "start" | "stop" | "restart";
const selectedAtom = atom<string | null>(null);
const pageSize = 12;
// Keep confirmed state during a refetch or SSE reconnect while workers answer.
function mergeChecking(rows: Guest[], previous?: Guest[]): Guest[] {
  const known = new Map(previous?.map(row => [row.key, row]));
  return rows.map(row => row.state === "checking" ? known.get(row.key) ?? row : row);
}
const listKey = ["workspace-guests", workspace];

async function request(path: string, init?: RequestInit) {
  const result = await workspaceFetch(api + path, init);
  if (result.status === 401)
    throw new Error(
      "This session has expired. Run ssh ui@ssh.tsiry-sandratraina.com for a new link.",
    );
  if (result.status === 403)
    throw new Error(
      "The gateway denied this operation. Check your sandbox quota.",
    );
  if (path === "/disks" && !result.ok) {
    const errors: Record<number,string> = {
      404:"The disk or sandbox is no longer available.",
      409:"The disk assignment changed, the sandbox is running, or the disk requires recovery. Refresh the disk list.",
      422:"Enter a disk name and a size between 1 and 32 GiB.",
      429:"This workspace has reached its disk limit on this worker.",
      507:"The worker has insufficient space for this disk.",
    };
    throw new Error(errors[result.status] ?? "The disk worker is unavailable (" + result.status + ").");
  }
  if (!result.ok)
    throw new Error(
      "The gateway could not complete the request (" + result.status + ").",
    );
  return result;
}
function GuestPicker({ items, loading, jump, close }: {
  items: Guest[];
  loading: boolean;
  jump: (guest: Guest) => void;
  close: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const matches = items.filter(g => [g.sdk_name, g.ssh_login, g.os, g.key].join(" ").toLowerCase().includes(query.trim().toLowerCase()));
  const active = Math.min(index, matches.length - 1);
  useEffect(() => {
    const element = dialog.current!;
    element.showModal();
    return () => element.close();
  }, []);
  useEffect(() => {
    dialog.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, query]);
  return (
    <dialog ref={dialog} className="ws-picker" aria-label="Jump to sandbox"
      onCancel={close} onClick={e => { if (e.target === dialog.current) close(); }}>
      <div className="ws-picker-panel">
        <label className="ws-picker-search">
          <IconSearch />
          <input autoFocus role="combobox" aria-label="Jump to sandbox" aria-controls="ws-matches"
            aria-expanded="true" aria-autocomplete="list" aria-activedescendant={active >= 0 ? "ws-match-" + active : undefined}
            placeholder="Search sandboxes by name or reference…" value={query}
            onChange={e => { setQuery(e.target.value); setIndex(0); }}
            onKeyDown={e => {
              if (e.nativeEvent.isComposing || !matches.length) return;
              if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                e.preventDefault();
                setIndex((active + (e.key === "ArrowDown" ? 1 : -1) + matches.length) % matches.length);
              } else if (e.key === "Enter") {
                e.preventDefault();
                jump(matches[active]);
              }
            }} />
        </label>
        <div id="ws-matches" role="listbox" aria-label="Sandboxes" className="ws-picker-results">
          {matches.map((g, i) => (
            <div role="option" id={"ws-match-" + i} key={g.key} aria-selected={active === i}
              onClick={() => jump(g)}>
              <GuestLogo os={g.os} /><strong>{g.sdk_name ?? g.ssh_login ?? g.os}</strong><small>{g.key.slice(0, 12)}</small>
              <span>{g.state}</span>
            </div>
          ))}
        </div>
        {loading && <Skeleton layout="sidebar" label="Loading sandbox results" />}
        {!loading && !matches.length && <p role="status">No matching sandboxes</p>}
        <footer>↑ ↓ Navigate　 ↵ Jump　 esc Close</footer>
      </div>
    </dialog>
  );
}
function SandboxActions({ name, children }: { name: string; children: ReactNode }) {
  const id = useId();
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const [opened, setOpened] = useState(false);
  useEffect(() => {
    if (!opened) return;
    const dismiss = (e: Event) => {
      if (!(e.target instanceof Node && menu.current?.contains(e.target))) menu.current?.hidePopover();
    };
    window.addEventListener("resize", dismiss);
    window.addEventListener("scroll", dismiss, true);
    return () => {
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("scroll", dismiss, true);
    };
  }, [opened]);
  return <>
    <button ref={trigger} className="ws-action-trigger" popoverTarget={id}
      title={`Actions for ${name}`} aria-label={`Actions for ${name}`}>
      <IconDotsVertical aria-hidden="true" />
    </button>
    <div ref={menu} id={id} popover="auto" className="ws-action-menu" role="group"
      aria-label={`Actions for ${name}`} onToggle={event => {
        const open = event.newState === "open";
        setOpened(open);
        if (!open || !trigger.current) return;
        const anchor = trigger.current.getBoundingClientRect();
        const panel = event.currentTarget;
        panel.style.left = Math.max(8, Math.min(anchor.left, document.documentElement.clientWidth - panel.offsetWidth - 8)) + "px";
        panel.style.top = (anchor.bottom + panel.offsetHeight + 12 <= window.innerHeight
          ? anchor.bottom + 4 : Math.max(8, anchor.top - panel.offsetHeight - 4)) + "px";
      }} onClick={event => {
        if (event.target instanceof Element && event.target.closest("button:enabled")) event.currentTarget.hidePopover();
      }}>
      {children}
    </div>
  </>;
}

function SandboxConfirmation({ operation, guest, pending, error, cancel, confirm }: {
  operation: "Stop" | "Delete"; guest: Guest; pending: boolean; error?: string; cancel: () => void; confirm: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => { dialog.current?.showModal(); }, []);
  return <dialog ref={dialog} className="ws-picker ws-delete" aria-labelledby="confirmation-title"
    aria-describedby="confirmation-description" onCancel={event => { event.preventDefault(); if (!pending) cancel(); }}>
    <h2 id="confirmation-title">{operation} {guest.ssh_login ?? guest.sdk_name ?? guest.os} {guest.parent_id ? "branch" : "sandbox"}?</h2>
    <p id="confirmation-description">{operation === "Stop" ? "Active sessions will disconnect. You can start this sandbox again from the dashboard." : guest.sdk_name ? "Deleting this sandbox ends its sessions and permanently deletes its private disk." : guest.parent_id ? "Deleting this branch ends its sessions and permanently deletes its saved disk changes and checkpoint. Its parent and other branches keep their files." : <>This removes sandbox <code>{guest.instance?.slice(0, 12)}</code> from your workspace and ends any active sessions.
      Your private disk is kept. An interactive SSH login with the same key creates a new sandbox using that disk. Automatic Rex reconnects keep it deleted.</>}</p>
    {error && <p role="alert" className="ws-error">{error}</p>}
    <div className="ws-actions"><button autoFocus disabled={pending} onClick={cancel}>Cancel</button>
      <button className="ws-destructive" disabled={pending} onClick={confirm}>{pending ? (operation === "Stop" ? "Stopping…" : "Deleting…") : operation + " sandbox"}</button></div>
  </dialog>;
}
export function Workspace() {
  const client = useQueryClient();
  const [selected, select] = useAtom(selectedAtom);
  const [tabs, setTabs] = useState<{ id: number; key: string; name: string }[]>([]);
  const [monitorKey, setMonitorKey] = useState<string | null>(null);
  const [activeId, setActiveId] = useState<number | null>(null);
  const nextTab = useRef(1);
  const panel = useRef<HTMLElement>(null);
  const [fullscreen, setFullscreen] = useState(false);
  useEffect(() => {
    const update = () => setFullscreen(document.fullscreenElement === panel.current);
    document.addEventListener("fullscreenchange", update);
    return () => document.removeEventListener("fullscreenchange", update);
  }, []);
  async function toggleFullscreen() {
    if (document.fullscreenElement === panel.current) {
      await document.exitFullscreen();
    } else if (fullscreen) {
      setFullscreen(false);
    } else if (panel.current) {
      try {
        await panel.current.requestFullscreen();
      } catch {
        setFullscreen(true);
      }
    }
  }
  const [panelOpen, setPanelOpen] = useState(false);
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [panelSize, setPanelSize] = useState(40);
  const content = useRef<HTMLDivElement>(null);
  const dragOffset = useRef(0);
  function resize(percent: number) {
    setPanelSize(Math.min(80, Math.max(20, Math.round(percent))));
  }
  const [live, setLive] = useState(false);
  const [incomingLink, setIncomingLink] = useState(incomingForkLink);
  const [sharing, setSharing] = useState<Guest | "import" | null>(incomingLink ? "import" : null);
  const [stopping, setStopping] = useState<Guest | null>(null);
  const [confirm, setConfirm] = useState<"restart" | null>(null);
  const guests = useQuery<Guest[]>({
    queryKey: listKey,
    queryFn: async () => {
      await authenticate();
      const rows: Guest[] = await (await request("/guests?preview=true")).json();
      return mergeChecking(rows, client.getQueryData<Guest[]>(listKey));
    },
  });
  const ready = guests.isSuccess;
  useEffect(() => {
    if (!ready) return;
    rememberWorkspace();
    if (incomingLink) history.replaceState(history.state, "", location.pathname);
  }, [ready, incomingLink]);
  useEffect(() => {
    if (!ready) return;
    const check = () => {
      if (document.visibilityState === "visible") void refreshSession(3900).catch(() => {
        void client.invalidateQueries({ queryKey: listKey });
      });
    };
    const timer = window.setInterval(check, 3600000);
    document.addEventListener("visibilitychange", check);
    let disposed = false;
    let retry: number;
    let events: EventSource;
    function connect() {
      events = new EventSource(api + "/events");
      events.addEventListener("guests", (event: MessageEvent<string>) => {
        client.setQueryData<Guest[]>(listKey, previous => mergeChecking(JSON.parse(event.data), previous));
        setLive(true);
      });
      events.onerror = () => {
        setLive(false);
        events.close();
        retry = window.setTimeout(async () => {
          await client.invalidateQueries({ queryKey: listKey });
          if (!disposed) connect();
        }, 3000);
      };
    }
    connect();
    return () => {
      disposed = true;
      events.close();
      clearInterval(timer);
      clearTimeout(retry);
      document.removeEventListener("visibilitychange", check);
    };
  }, [ready, client]);
  const items = guests.data ?? [];
  const monitored = items.find(g => g.key === monitorKey);
  useEffect(() => {
    if (monitorKey && monitored?.state !== "running") setMonitorKey(null);
  }, [monitorKey, monitored?.state]);
  const current = items.find((g) => g.key === selected) ?? items[0];
  const activeTab = tabs.find(t => t.id === activeId);
  const shellGuest = activeTab ? items.find(g => g.key === activeTab.key) : current;
  const [shells, setShells] = useState<Record<string, "starting" | "checking" | "retry">>({});
  const shellStatus = useCallback((key: string, status?: "starting" | "checking" | "retry") => {
    setShells(previous => {
      const next = { ...previous };
      if (status) next[key] = status;
      else delete next[key];
      return next;
    });
  }, []);
  const finishProbe = useCallback((key: string, ready: boolean) => {
    shellStatus(key, ready ? undefined : "retry");
  }, [shellStatus]);
  const action = useMutation({
    mutationFn: async ({ key, op }: { key: string; op: Operation }) => {
      await request("/guests/" + key + "/" + op, { method: "POST" });
    },
    onMutate: ({ key, op }) => {
      if (op !== "stop") shellStatus(key, "starting");
    },
    onError: (_, {key, op}) => {
      if (op !== "stop") shellStatus(key);
    },
    onSuccess: async (_, {key, op}) => {
      shellStatus(key, op === "stop" ? undefined : "checking");
      setStopping(null);
      setConfirm(null);
      await client.invalidateQueries({ queryKey: listKey });
    },
  });
  const branch = useMutation({
    mutationFn: (g: Guest) => request("/guests/" + g.key + "/instances/" + g.instance + "/branch", { method: "POST" }),
    onSuccess: () => client.invalidateQueries({ queryKey: listKey }),
  });
  const [deleting, setDeleting] = useState<Guest | null>(null);
  const removal = useMutation({
    mutationFn: async (g: Guest) => {
      await request("/guests/" + g.key + "/instances/" + g.instance, { method: "DELETE" });
    },
    onSuccess: async (_, g) => {
      shellStatus(g.key);
      setDeleting(null);
      const remaining = tabs.filter(t => t.key !== g.key);
      setTabs(remaining);
      if (!remaining.some(t => t.id === activeId)) setActiveId(remaining[0]?.id ?? null);
      if (!remaining.length) setPanelOpen(false);
      client.setQueryData<Guest[]>(listKey, rows => rows?.filter(row => row.instance !== g.instance));
      await client.invalidateQueries({ queryKey: listKey });
    },
  });
  const [diskGuest,setDiskGuest] = useState("");
  const [view, setView] = useState<"disks" | "list" | "access" | "key" | "usage" | "workers" | "api-keys">("list");
  const identity = useQuery<{ fingerprint: string }>({
    queryKey: ["workspace-identity", workspace],
    enabled: view === "key",
    queryFn: async () => {
      await authenticate();
      return (await request("/session")).json();
    },
  });
  const [search, setSearch] = useState("");
  const [page, setPage] = useState(1);
  const [filter, setFilter] = useState("all");
  const [copied, setCopied] = useState("");
  const [picker, setPicker] = useState(false);
  const [jumped, setJumped] = useState("");
  useEffect(() => {
    function shortcut(e: KeyboardEvent) {
      if (document.querySelector(".machine-monitor[open], .ws-delete[open]")) return;
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        e.stopPropagation();
        if (!e.repeat) setPicker(value => !value);
      }
    }
    window.addEventListener("keydown", shortcut, true);
    return () => window.removeEventListener("keydown", shortcut, true);
  }, []);
  function jump(g: Guest) {
    setPicker(false);
    setConfirm(null);
    setSearch("");
    setFilter("all");
    select(g.key);
    setJumped(g.key);
    setPage(Math.floor(items.findIndex(item => item.key === g.key) / pageSize) + 1);
    setView("list");
    requestAnimationFrame(() => {
      const row = document.getElementById("guest-" + g.key);
      row?.focus({ preventScroll: true });
      row?.scrollIntoView({ block: "nearest" });
      const main = row?.closest("main");
      const header = main?.querySelector(".ws-sticky-header");
      if (main && header && row) {
        main.scrollTop -= Math.max(0, header.getBoundingClientRect().bottom - row.getBoundingClientRect().top);
      }
    });
  }
  const visible = items.filter(
    (g) =>
      (filter === "all" || g.state === filter) &&
      [g.sdk_name, g.ssh_login, g.os, g.key].join(" ").toLowerCase().includes(search.toLowerCase()),
  );
  const pages = Math.max(1, Math.ceil(visible.length / pageSize));
  const currentPage = Math.min(page, pages);
  const first = (currentPage - 1) * pageSize;
  const pageItems = visible.slice(first, first + pageSize);
  useEffect(() => {
    if (page > pages) setPage(pages);
  }, [page, pages]);
  useEffect(() => cancelWarmMonitor, []);
  useEffect(() => {
    for (const g of guests.data ?? []) {
      if (g.state !== "running") forgetMonitor(api + "/guests/" + g.key + "/monitor");
    }
  }, [guests.data]);
  const firstRunning = pageItems.find(g => g.state === "running");
  const warmKey = firstRunning?.key;
  const warmInstance = firstRunning?.instance;
  useEffect(() => {
    if (!ready || monitorKey || !warmKey || view !== "list") return;
    const timer = setTimeout(() => {
      if (document.visibilityState === "visible") warmMonitor(warmInstance || warmKey, api + "/guests/" + warmKey + "/monitor");
    }, 600);
    return () => clearTimeout(timer);
  }, [ready, monitorKey, warmKey, warmInstance, view]);
  const xnu = pageItems.find(g => g.os.toLowerCase() === "xnu" && g.state === "running");
  useEffect(() => {
    if (!ready || !xnu?.instance || monitorKey || view !== "list") return;
    const id = xnu.instance, endpoint = api + "/guests/" + xnu.key + "/monitor";
    const prepare = () => {
      if (document.visibilityState === "visible") warmMonitor(id, endpoint, true);
    };
    prepare();
    const timer = setInterval(prepare, 75_000);
    document.addEventListener("visibilitychange", prepare);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", prepare);
    };
  }, [ready, xnu?.instance, xnu?.key, monitorKey, view]);
  const count = items.filter((g) => g.state === "running").length;
  function open(g: Guest, newTab = false) {
    if (shells[g.key] || g.state !== "running") return;
    select(g.key);
    let tab = (!newTab || g.os === "zircon") && tabs.find(t => t.key === g.key);
    if (!tab) {
      tab = { id: nextTab.current++, key: g.key, name: g.sdk_name ?? g.ssh_login ?? g.os };
      const created = tab;
      setTabs(existing => [...existing, created]);
    }
    setActiveId(tab.id);
    setPanelOpen(true);
    setConfirm(null);
    action.reset();
  }
  function closeTab(id: number) {
    const remaining = tabs.filter(t => t.id !== id);
    setTabs(remaining);
    if (id === activeId) {
      const index = tabs.findIndex(t => t.id === id);
      setActiveId(remaining[Math.min(index, remaining.length - 1)]?.id ?? null);
    }
    if (!remaining.length) {
      if (document.fullscreenElement === panel.current) void document.exitFullscreen();
      setFullscreen(false);
      setPanelOpen(false);
    }
  }
  function change(g: Guest, op: Operation) {
    select(g.key);
    action.reset();
    if (op === "start") action.mutate({ key: g.key, op });
    else if (op === "stop") { setConfirm(null); setStopping(g); }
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
  const connectionGuide = (
    <>
      <label>Connect to a sandbox</label>
      {command(
        "ssh " +
          (current?.ssh_login ?? current?.os ?? "alpine") +
          "@ssh.tsiry-sandratraina.com",
      )}
      <label>Connect with <a className="ws-rex-link" href="https://www.superlogical.com/rex"
        target="_blank" rel="noopener noreferrer">Rex</a></label>
      <p>Choose <strong>Add Host</strong> and paste this address.</p>
      {command("ssh://" + (current?.ssh_login ?? "debian") + "@ssh.tsiry-sandratraina.com")}
      <p>Connect with the SSH key you used for this workspace, then open the sandbox terminal.</p>
    </>
  );
  const runningCounter = (
          <div className="ws-counter">
            <span className={live ? "ws-live on" : "ws-live"}>
              <i />
              {live ? "Live" : ready ? "Reconnecting" : "Connecting"}
            </span>
            {guests.isPending ? <Skeleton layout="inline" label="Loading running count" /> : <strong>{count}</strong>} running
          </div>
  );
  return (
    <div className={"guest-workspace min-h-screen" + (sidebarOpen ? "" : " ws-nav-hidden")}>
      {items.filter(g => shells[g.key] === "checking").map(g =>
        <ShellProbe key={g.key} guest={g.key} serial={g.os === "zircon"} finish={finishProbe} />
      )}
      <header className="ws-top">
        <a className="ws-brand" href="/">
          <img src="/ui/logo.svg" alt="" />
          unkernel <span className="ws-brand-suffix">ssh</span>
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
          aria-haspopup="dialog"
          onClick={() => setPicker(true)}
        >
          <IconSearch />
          Jump to<kbd aria-hidden="true">{/Mac|iPhone|iPad/.test(navigator.platform) ? "⌘ K" : "Ctrl K"}</kbd>
        </button>
        <div className="ws-layout-tools">
          <button aria-label="Toggle sidebar" title="Toggle sidebar" aria-controls="ws-sidebar"
            aria-expanded={sidebarOpen} onClick={() => setSidebarOpen(v => !v)}><IconLayoutSidebar /></button>
          <button aria-label="Toggle terminal panel" title="Toggle terminal panel" aria-controls="ws-panel"
            aria-expanded={panelOpen} onClick={() => setPanelOpen(v => !v)}><IconLayoutBottombar /></button>
        </div>
      </header>
      {sharing && ready && <CheckpointShares request={request} initialLink={incomingLink}
        close={() => { setSharing(null); setIncomingLink(undefined); }}
        source={sharing === "import" ? undefined : {
          name: sharing.name ?? sharing.os, path: `/guests/${sharing.key}/instances/${sharing.instance}/share`,
        }}
        imported={() => { void client.invalidateQueries({ queryKey: listKey }); }} />}
      {stopping && items.some(g => g.key === stopping.key && g.instance === stopping.instance) &&
        <SandboxConfirmation operation="Stop" guest={stopping} pending={action.isPending} error={action.error?.message}
          cancel={() => { setStopping(null); action.reset(); }} confirm={() => action.mutate({ key: stopping.key, op: "stop" })} />}
      {deleting && <SandboxConfirmation operation="Delete" guest={deleting} pending={removal.isPending} error={removal.error?.message}
        cancel={() => setDeleting(null)} confirm={() => removal.mutate(deleting)} />}
      {monitored?.state === "running" && (
        <MachineMonitor machine={{ id: monitored.instance || monitored.key, name: monitored.os, metadata: { os: monitored.os, cpus: monitored.cpus } }}
          endpoint={api + "/guests/" + monitored.key + "/monitor"} close={() => setMonitorKey(null)} />
      )}
      {picker && <GuestPicker items={items} loading={guests.isPending} jump={jump} close={() => setPicker(false)} />}
      <aside id="ws-sidebar" className="ws-nav" hidden={!sidebarOpen}>
        <div className="ws-navlabel">Workspace</div>
        <button
          aria-current={view === "list" ? "page" : undefined}
          onClick={() => setView("list")}
        >
          <IconCube />
          Sandboxes
        </button>
        <button aria-current={view === "disks" ? "page" : undefined} onClick={() => setView("disks")}><IconDatabase />Disks</button>
        <button aria-current={view === "workers" ? "page" : undefined} onClick={() => setView("workers")}>
          <IconServer />Private workers
        </button>
        <button aria-current={view === "usage" ? "page" : undefined} onClick={() => setView("usage")}>
          <IconChartBar />
          Usage
        </button>
        <button
          aria-current={view === "access" ? "page" : undefined}
          onClick={() => setView("access")}
        >
          <IconKey />
          SSH access
        </button>
        <button aria-current={view === "api-keys" ? "page" : undefined} onClick={() => setView("api-keys")}>
          <IconCode /> API keys
        </button>
        <button aria-current={view === "key" ? "page" : undefined} onClick={() => setView("key")}>
          <IconFingerprint />
          SSH fingerprint
        </button>
        <a href="https://unkernel.dev" target="_blank" rel="noopener noreferrer">
          <IconArrowUpRight />
          unkernel.dev
        </a>
      </aside>
      <div className="ws-content" ref={content}>
      <main className="ws-main">
        <div className="ws-heading">
          <h1>{view === "disks" ? "Disks" : view === "workers" ? "Private workers" : view === "usage" ? "Usage" : view === "key" ? "SSH fingerprint" : view === "access" ? "SSH access" : view === "api-keys" ? "API keys" : "Sandboxes"}</h1>
          {view === "access" && runningCounter}
        </div>
          {view === "list" && (
            <div className="ws-tools ws-sticky-header">
              <label className="ws-search">
                <IconSearch />
                <input
                  aria-label="Search sandboxes"
                  placeholder="Search by sandbox or reference"
                  value={search}
                  onChange={(e) => { setSearch(e.target.value); setPage(1); }}
                />
              </label>
              <label className="ws-filter">
                <IconAdjustmentsHorizontal />
                <select
                  aria-label="Filter by state"
                  value={filter}
                  onChange={(e) => { setFilter(e.target.value); setPage(1); }}
                >
                  <option value="all">All states</option>
                  {Array.from(new Set(items.map((g) => g.state)))
                    .sort()
                    .map((v) => (
                      <option key={v}>{v}</option>
                    ))}
                </select>
              </label>
              {guests.isPending ? <Skeleton layout="inline" label="Loading sandbox count" /> : <span>
                {visible.length} {visible.length === 1 ? "sandbox" : "sandboxes"}
              </span>}
              <button onClick={() => setSharing("import")}><IconLink size={16} /> Share &amp; fork</button>
              {runningCounter}
            </div>
          )}
        {view === "list" && guests.error && (
          <p className="ws-error" role="alert">
            {guests.error.message}
          </p>
        )}
        {view === "disks" && <Disks guests={items} initialKey={diskGuest} request={request} />}
        {view === "workers" && <PrivateWorkers request={request} command={command} />}
        {view === "usage" && <Usage request={request} />}
        {view === "api-keys" && <ApiKeys request={request} />}
        {view === "key" && (
          <section className="ws-guide ws-identity">
            <div>
              <label>SSH key used for this workspace</label>
              {identity.isPending && <Skeleton layout="inline" label="Loading SSH fingerprint" />}
              {identity.error && <p role="alert" className="ws-error">{identity.error.message}</p>}
              {identity.data && command(identity.data.fingerprint)}
            </div>
          </section>
        )}
        {view === "access" && (
          <section className="ws-guide">
            <div>
              <IconKey size={30} />
              <h2>Connect with SSH</h2>
              <p>Use the same SSH key to return to your sandboxes.</p>
            </div>
            <div>
              <label>Open your dashboard</label>
              {command("ssh ui@ssh.tsiry-sandratraina.com")}
              {connectionGuide}
            </div>
          </section>
        )}
        {view === "list" && (
          <>
            {(!ready || items.length > 0) && <div className="ws-scroll">
              <table className="ws-table">
                <thead>
                  <tr>
                    <th>Sandbox</th>
                    <th>Status</th>
                    <th>Reference</th>
                    <th>vCPUs</th>
                    <th>Memory</th>
                    <th title="Reserved sandbox disk capacity">Disk reserved</th>
                    <th>Actions</th>
                  </tr>
                </thead>
                <tbody>
                  {guests.isPending && (
                    <tr><td colSpan={7}><Skeleton label="Loading your sandboxes" /></td></tr>
                  )}
                  {pageItems.map((g) => (
                    <tr key={g.key} id={"guest-" + g.key} tabIndex={-1} className={jumped === g.key ? "ws-jumped" : undefined}>
                      <td>
                        <GuestLogo os={g.os} />
                        {g.sdk_name ?? g.os}
                        {g.sdk_name && <span title="Operating system">{g.os}</span>}
                        {g.network && <details className="ws-branch-access">
                          <summary aria-label={`Private network for ${g.os}`}><IconChevronRight size={14} />{g.network.hostname.split(".")[0]}</summary>
                          {command(`ping ${g.network.hostname}`)}
                          <code>{g.network.ip}</code>
                        </details>}
                        {g.ssh_login ? (
                          <details className="ws-branch-access">
                            <summary aria-label={`SSH command for ${g.ssh_login}`}>
                              <IconChevronRight size={14} aria-hidden="true" />
                              {g.ssh_login}
                            </summary>
                            {command(`ssh ${g.ssh_login}@ssh.tsiry-sandratraina.com`)}
                          </details>
                        ) : g.parent_id && <span title={"Branched from " + g.parent_id}><IconGitBranch size={14} /> {g.name}</span>}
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
                      <td>{g.cpus ?? "—"}</td>
                      <td>{capacity(g.memory_mib == null ? null : g.memory_mib * 1024 ** 2)}</td>
                      <td>{capacity(g.disk_bytes)}</td>
                      <td>
                        <SandboxActions name={g.sdk_name ?? g.ssh_login ?? g.os}>
                          {shells[g.key] && (shells[g.key] !== "retry" || g.state === "running") ? (
                            shells[g.key] === "retry" ?
                              <button onClick={() => shellStatus(g.key, "checking")}>
                                <IconRefresh />Retry shell
                              </button> :
                              <button disabled aria-busy="true" title="Waiting for the guest shell">
                                <IconLoader2 className="ws-shell-spinner" />Starting…
                              </button>
                          ) : g.state === "running" ? (
                            <button
                              title="Open terminal"
                              aria-label={`Open terminal for ${g.ssh_login ?? g.os}`}
                              onClick={() => open(g)}
                            >
                              <IconTerminal2 aria-hidden="true" />Open terminal
                            </button>
                          ) : (
                            <button
                              disabled={
                                action.isPending ||
                                ["checking", "stopping", "unavailable"].includes(g.state)
                              }
                              onClick={() => change(g, "start")}
                            >
                              <IconPlayerPlay />
                              Start
                            </button>
                          )}
                          {g.state === "running" && (
                            <>
                              <button
                                title={"Restart " + g.os}
                                aria-label={"Restart " + g.os}
                                disabled={action.isPending}
                                onClick={() => change(g, "restart")}
                              >
                                <IconRefresh />Restart
                              </button>
                              <button
                                title={"Stop " + g.os}
                                aria-label={"Stop " + g.os}
                                disabled={action.isPending}
                                onClick={() => change(g, "stop")}
                              >
                                <IconPlayerStop />Stop
                              </button>
                            </>
                          )}
                          {g.disk_node && <button onClick={() => {setDiskGuest(g.key); setView("disks");}}><IconDatabase />Attach disk…</button>}
                          <button aria-label={(g.os.endsWith("-vm") ? "Branch disks " : "Live branch ") + g.os}
                            title={g.os.endsWith("-vm")
                              ? (g.can_branch ? "Copy the saved disks. Start the branch to boot a fresh VM." : "Stop the VM to branch its disks.")
                              : (g.can_branch ? "Capture RAM and disk. Start the branch to resume it." : "Live branching unavailable for this sandbox")}
                            disabled={!g.can_branch || !g.instance || branch.isPending}
                            onClick={() => branch.mutate(g)}>
                            {branch.isPending && branch.variables?.key === g.key ? <IconLoader2 className="ws-shell-spinner" /> : <IconGitBranch />}
                            {g.os.endsWith("-vm") ? "Branch disks" : "Live branch"}
                          </button>
                          {g.can_share && g.instance && <button onClick={() => setSharing(g)}>
                            <IconLink />Publish checkpoint
                          </button>}
                          <button aria-label={"Monitor " + g.os} title={"Monitor " + g.os}
                            onFocus={() => warmMonitor(g.instance || g.key, api + "/guests/" + g.key + "/monitor")}
                            onPointerEnter={() => { if (g.state === "running") warmMonitor(g.instance || g.key, api + "/guests/" + g.key + "/monitor"); }}
                            disabled={g.state !== "running"} onClick={() => setMonitorKey(g.key)}>
                            <IconActivity />Monitor
                          </button>
                          <button title={"Delete " + g.os + " sandbox"} aria-label={"Delete " + g.os + " sandbox"}
                            disabled={!g.instance || action.isPending || g.state === "unavailable"}
                            onClick={() => { removal.reset(); setConfirm(null); setDeleting(g); }}>
                            <IconTrash />Delete
                          </button>
                        </SandboxActions>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>}
            {pages > 1 && <nav className="ws-pagination" aria-label="Sandbox pages">
              <span aria-live="polite">{first + 1}–{first + pageItems.length} of {visible.length}</span>
              <button aria-label="Previous page" disabled={currentPage === 1} onClick={() => setPage(currentPage - 1)}><IconChevronLeft /></button>
              <span>Page {currentPage} of {pages}</span>
              <button aria-label="Next page" disabled={currentPage === pages} onClick={() => setPage(currentPage + 1)}><IconChevronRight /></button>
            </nav>}
            {ready && !items.length && (
              <section className="ws-guide">
                <div>
                  <IconCube size={32} />
                  <h2>No sandboxes yet</h2>
                  <p>
                    Connect with your SSH key to create your first sandbox. It
                    will appear here when it starts.
                  </p>
                </div>
                <div>
                  {connectionGuide}
                </div>
              </section>
            )}
            {ready && items.length > 0 && !visible.length && (
              <p className="ws-note">No sandboxes match your search.</p>
            )}
          </>
        )}
        {confirm && current && (
          <div
            className="ws-confirm"
            role="alertdialog"
            aria-label={confirm + " sandbox"}
          >
            <p>
              Restart {current.os}? Active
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
        {branch.error && <p role="alert">{branch.error.message}</p>}
        {action.error && !stopping && (
          <p className="ws-error" role="alert">
            {action.error.message}
          </p>
        )}
      </main>
      <section ref={panel} id="ws-panel" className={fullscreen ? "ws-term ws-fullscreen" : "ws-term"} aria-label="Terminal panel" hidden={!panelOpen}
        style={{ height: panelSize + "%" }}>
        <div className="ws-divider-handle" role="separator" tabIndex={0} aria-label="Resize terminal panel"
          aria-orientation="horizontal" aria-controls="ws-panel" aria-valuemin={20} aria-valuemax={80}
          aria-valuenow={panelSize} aria-valuetext={panelSize + "%"}
          onPointerDown={e => {
            if (e.button !== 0) return;
            e.currentTarget.setPointerCapture(e.pointerId);
            dragOffset.current = e.clientY - e.currentTarget.getBoundingClientRect().top;
          }}
          onPointerMove={e => {
            if (!e.currentTarget.hasPointerCapture(e.pointerId) || !content.current) return;
            const area = content.current.getBoundingClientRect();
            resize((area.bottom - e.clientY + dragOffset.current) / area.height * 100);
          }}
          onKeyDown={e => {
            if (e.key === "ArrowUp" || e.key === "ArrowDown") {
              e.preventDefault();
              resize(panelSize + (e.key === "ArrowUp" ? 5 : -5));
            }
          }}
        />
        <div className="ws-termbar">
          <div className="ws-shell-tabs" aria-label="Open terminals">
            {tabs.map(t => (
              <div key={t.id} className="ws-shell-tab">
                <button aria-pressed={t.id === activeId} onClick={() => setActiveId(t.id)}>
                  <IconTerminal2 />{t.name} {t.id}
                </button>
                <button aria-label={`Close ${t.name} terminal ${t.id}`} title="Close tab"
                  onClick={() => closeTab(t.id)}><IconX /></button>
              </div>
            ))}
          </div>
          <button aria-label="New terminal tab"
            title={activeTab && shellGuest?.os === "zircon" ? "Zircon provides one serial console" : "New terminal tab"}
            disabled={shellGuest?.state !== "running" || !!shells[shellGuest.key] || (!!activeTab && shellGuest.os === "zircon")}
            onClick={() => shellGuest && open(shellGuest, true)}><IconPlus /></button>
          <button className="ws-fullscreen-button" aria-label={fullscreen ? "Exit fullscreen" : "Enter fullscreen"}
            aria-pressed={fullscreen} title={fullscreen ? "Exit fullscreen" : "Enter fullscreen"}
            onClick={() => void toggleFullscreen()}>{fullscreen ? <IconMinimize /> : <IconMaximize />}</button>
        </div>
        <div className="ws-shell-panes">
          {tabs.map(t => (
            <div key={t.id} className="ws-shell-pane" inert={t.id !== activeId}
              aria-hidden={t.id !== activeId}>
              {shells[t.key] ? <div className="ws-note">{shells[t.key] === "retry" ? "Shell check timed out." : "Waiting for the guest shell…"}</div> : items.find(g => g.key === t.key)?.state === "running" ? (
                <ShellConsole id={t.key} endpoint={api + "/guests/" + t.key + "/terminal"} />
              ) : <div className="ws-note">This sandbox is unavailable.</div>}
            </div>
          ))}
          {!tabs.length && <div className="ws-note">Select a running sandbox and choose Open terminal.</div>}
        </div>
      </section>
      </div>
      <footer className="ws-footer">
        <span>
          <IconTerminal2 />
          workspace /{" "}
          {view === "disks" ? "disks" : view === "usage" ? "usage" : view === "key" ? "fingerprint" : view === "access" ? "ssh" : view === "api-keys" ? "api keys" : "sandboxes"}
        </span>
        <span>
          <i className={live ? "on" : ""} />
          {live ? "Event stream connected" : "Event stream offline"}
        </span>
      </footer>
    </div>
  );
}
