// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Skeleton } from "../shared/Skeleton";
import { useRef, useState } from "react";
import { Link, useRouter } from "@tanstack/react-router";
import { useMutation, useQuery } from "@tanstack/react-query";
import {
  Cable,
  Network,
  GitBranch,
  X,
  Keyboard,
  Layers3,
  LogOut,
  Plus,
  Search,
} from "lucide-react";
import {
  OsIcon,
  osName,
  memory,
  diskNames,
} from "../machines/components/GuestMetadata";
import { queries, request, store, tokenAtom } from "../shared/client";
import { useBranchMachine } from "../machines/useBranchMachine";
import { isActive, machines, type Machine } from "../machines/api";

function newestFirst(guests: Machine[]) {
  return [...guests].reverse();
}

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
  const result = useQuery({
    ...machines,
    enabled: connected,
    select: newestFirst,
  });
  const cluster = useQuery({
    queryKey: ["cluster-dashboard-url"],
    enabled: connected,
    staleTime: Infinity,
    queryFn: async (): Promise<string | null> => {
      const response = await fetch("/v1/cluster-dashboard", {
        headers: { Authorization: "Bearer " + store.get(tokenAtom) },
        redirect: "error",
      });
      return response.ok ? response.json() : null;
    },
  });
  const [filter, setFilter] = useState("");
  const terms = filter.trim().toLowerCase().split(/\s+/);
  const guests = (result.data ?? []).filter((m) => {
    const meta = m.metadata;
    const text = [
      m.name,
      m.id,
      m.state,
      meta && osName(meta),
      meta?.distro,
      meta && memory(meta),
      meta && diskNames(meta),
      meta && `${meta.cpus} vCPU`,
    ]
      .join(" ")
      .toLowerCase();
    return terms.every((term) => text.includes(term));
  });
  const branch = useBranchMachine();
  const router = useRouter();
  const dialog = useRef<HTMLDialogElement>(null);
  const [deleteId, setDeleteId] = useState<string | null>(null);
  const remove = useMutation({
    mutationFn: (id: string) => request("/" + id, { method: "DELETE" }),
    onSuccess: async (_, id) => {
      dialog.current?.close();
      if (router.state.location.pathname === "/machines/" + id)
        await router.navigate({ to: "/" });
      await queries.invalidateQueries({ queryKey: machines.queryKey });
    },
  });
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
              {cluster.data && (
                <a href={cluster.data}>
                  <Network />
                  Cluster
                </a>
              )}
              {result.isPending && (
                <Skeleton label="Loading guests" layout="sidebar" />
              )}
              {!!result.data?.length && (
                <>
                  <div className="navlabel guests">Guests</div>
                  <div className="guest-filter-field">
                    <Search size={14} aria-hidden="true" />
                    <input
                      type="search"
                      className="guest-filter"
                      aria-label="Filter guest machines"
                      placeholder="Filter guests…"
                      value={filter}
                      onChange={(e) => setFilter(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Escape" && filter) {
                          e.preventDefault();
                          e.stopPropagation();
                          setFilter("");
                        }
                      }}
                    />
                  </div>
                  {!guests.length && (
                    <p className="guest-filter-empty">No matching guests</p>
                  )}
                  {guests.map((m) => {
                    const meta = m.metadata;
                    const summary =
                      meta &&
                      [
                        osName(meta),
                        meta.cpus + (meta.cpus === 1 ? " vCPU" : " vCPUs"),
                        memory(meta) + " RAM",
                        diskNames(meta),
                      ].join(" · ");
                    return (
                      <div className="sidebar-machine" key={m.id}>
                        <Link
                          to="/machines/$id"
                          params={{ id: String(m.id) }}
                          onClick={close}
                          title={summary ? m.name + "\n" + summary : m.name}
                        >
                          <OsIcon meta={m.metadata} />
                          <span className="sidebar-machine-name">{m.name}</span>
                          <i
                            className={"navstate " + m.state}
                            aria-label={m.state}
                          />
                          {summary && (
                            <span className="sidebar-specs">{summary}</span>
                          )}
                        </Link>
                        <div className="sidebar-machine-actions">
                          <button
                            type="button"
                            aria-label={"Branch " + m.name}
                            title={
                              m.can_branch
                                ? "Branch machine"
                                : "Branching unavailable"
                            }
                            disabled={!m.can_branch || branch.isPending}
                            onClick={() => branch.mutate(m.id)}
                          >
                            <GitBranch />
                          </button>
                          <button
                            type="button"
                            aria-label={"Delete " + m.name}
                            title={
                              isActive(m)
                                ? "Stop machine before deleting"
                                : "Delete machine"
                            }
                            disabled={isActive(m) || remove.isPending}
                            onClick={() => {
                              remove.reset();
                              setDeleteId(m.id);
                              dialog.current?.showModal();
                            }}
                          >
                            <X />
                          </button>
                        </div>
                        {branch.isError && branch.variables === m.id && (
                          <p role="alert">{branch.error.message}</p>
                        )}
                      </div>
                    );
                  })}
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
      <dialog
        ref={dialog}
        className="delete-dialog"
        aria-labelledby="sidebar-delete-title"
        onClose={() => setDeleteId(null)}
      >
        <h2 id="sidebar-delete-title">
          Delete{" "}
          {result.data?.find((m) => m.id === deleteId)?.name ?? "machine"}?
        </h2>
        {remove.isError && <p role="alert">{remove.error.message}</p>}
        <div className="delete-dialog-actions">
          <button autoFocus onClick={() => dialog.current?.close()}>
            Cancel
          </button>
          <button
            disabled={deleteId === null || remove.isPending}
            onClick={() => deleteId !== null && remove.mutate(deleteId)}
          >
            Confirm delete
          </button>
        </div>
      </dialog>
    </aside>
  );
}
