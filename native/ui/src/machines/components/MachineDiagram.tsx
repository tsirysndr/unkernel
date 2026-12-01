// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import type { ReactNode } from "react";
import { Link } from "@tanstack/react-router";
import { Cpu, GitBranch, Server } from "lucide-react";
import { type Machine } from "../api";

function MachineNode({
  id,
  label,
  name,
  current,
  exists = true,
  children,
}: {
  id: number;
  label: string;
  name: string;
  current?: boolean;
  exists?: boolean;
  children?: ReactNode;
}) {
  const content = (
    <>
      {current ? <Cpu /> : <GitBranch />}
      <div>
        <small>{label}</small>
        <strong>{name}</strong>
      </div>
    </>
  );
  return (
    <div className="node" aria-current={current ? "page" : undefined}>
      {current || !exists ? (
        content
      ) : (
        <Link
          className="node-link"
          to="/machines/$id"
          params={{ id: String(id) }}
        >
          {content}
        </Link>
      )}
      {children}
    </div>
  );
}

function BranchEdge({ continues = false }: { continues?: boolean }) {
  return (
    <svg
      className="branch-edge"
      aria-hidden="true"
      viewBox="0 0 24 64"
      preserveAspectRatio="none"
    >
      <path d="M 1 0 V 40 H 24" />
      {continues && <path d="M 1 40 V 64" />}
    </svg>
  );
}

export function MachineDiagram({
  machine,
  inventory,
  branchAction,
}: {
  machine: Machine;
  inventory: Machine[];
  branchAction: (source: Machine) => ReactNode;
}) {
  const parent = inventory.find((m) => m.id === machine.parent_id);
  const children = inventory.filter((m) => m.parent_id === machine.id);
  const current = (
    <>
      <MachineNode
        id={machine.id}
        name={machine.name}
        label={
          machine.parent_id === null ? "Managed process" : "Current branch"
        }
        current
      >
        {branchAction(machine)}
      </MachineNode>
      {children.length > 0 && (
        <ul className="branch-list">
          {children.map((child, index) => (
            <li key={child.id}>
              <BranchEdge continues={index < children.length - 1} />
              <MachineNode id={child.id} name={child.name} label="Child branch">
                {branchAction(child)}
              </MachineNode>
            </li>
          ))}
        </ul>
      )}
    </>
  );
  return (
    <figure
      className="topology"
      aria-label="Machine host and branch relationships"
    >
      <div className="node host-node">
        <Server />
        <div>
          <small>API host</small>
          <strong>{location.host}</strong>
        </div>
      </div>
      <svg className="host-edge" aria-hidden="true">
        <line x1="0" y1="50%" x2="100%" y2="50%" />
      </svg>
      <div className="machine-tree">
        {machine.parent_id === null ? (
          current
        ) : (
          <>
            <MachineNode
              id={machine.parent_id}
              name={parent?.name ?? "Deleted machine #" + machine.parent_id}
              label="Branched from"
              exists={!!parent}
            >
              {parent && branchAction(parent)}
            </MachineNode>
            <ul className="branch-list">
              <li>
                <BranchEdge />
                {current}
              </li>
            </ul>
          </>
        )}
      </div>
    </figure>
  );
}
