// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { deleteBranch } from "./delete-branch.ts";
import { type BranchNode, branchUrl, family } from "./branch-history.ts";

export function BranchIcon({ add = false }: { add?: boolean } = {}) {
    return (
        <svg
            aria-hidden="true"
            width="15"
            height="15"
            viewBox={add ? "0 0 27 24" : "0 0 24 24"}
            fill="none"
            stroke="currentColor"
            strokeWidth="1.7"
        >
            <circle cx="6" cy="5" r="2.6" />
            <circle cx="6" cy="19" r="2.6" />
            <circle cx="18" cy="6" r="2.6" />
            <path d="M6 8v8m0-1c0-5 12 0 12-6" />
            {add && <path d="M21 13v9m-4.5-4.5h9" strokeWidth="2.3" />}
        </svg>
    );
}

const palette = ["#00ffd7", "#a889ff", "#ffca8a", "#76bcff", "#ed89ae"];

export function BranchGraph({ id, close }: { id: string; close: () => void }) {
    const dialog = useRef<HTMLDialogElement>(null);

    const [selected, select] = useState<BranchNode>();

    const [busy, setBusy] = useState(false);

    const [error, setError] = useState("");

    const cancel = useRef<HTMLButtonElement>(null);

    useEffect(() => {
        if (selected) cancel.current?.focus();
    }, [selected]);

    async function confirm(node: BranchNode) {
        setBusy(true);
        setError("");
        try {
            await deleteBranch(node);
            select(undefined);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        } finally {
            setBusy(false);
        }
    }

    const [rows, setRows] = useState(() => family(id));

    useEffect(() => {
        dialog.current?.showModal();

        const refresh = () => setRows(family(id));

        window.addEventListener("storage", refresh);
        window.addEventListener("try-lineage", refresh);
        return () => {
            window.removeEventListener("storage", refresh);
            window.removeEventListener("try-lineage", refresh);
        };
    }, [id]);

    const index = new Map(rows.map((n, i) => [n.id, i]));
    // Recycle a lane once the last edge leaving its node has been drawn.
    const lastChild = new Map<string, number>();
    rows.forEach((node, i) => {
        if (node.parent) lastChild.set(node.parent, i);
    });
    const lanes: number[] = [],
        ends: number[] = [];
    rows.forEach((node, i) => {
        const parent = node.parent ? index.get(node.parent) : undefined;
        let lane =
            parent !== undefined && lastChild.get(node.parent!) === i
                ? lanes[parent]!
                : ends.findIndex((end) => end < i);
        if (lane < 0) lane = ends.length;
        lanes.push(lane);
        ends[lane] = lastChild.get(node.id) ?? i;
    });
    const w = Math.max(48, 32 + ends.length * 16);
    const heights = rows.map((node) => (node.description ? 76 : 58));
    let totalHeight = 0;
    const centers = heights.map((height) => {
        const center = totalHeight + height / 2;
        totalHeight += height;
        return center;
    });

    const x = (i: number) => 18 + lanes[i]! * 16,
        y = (i: number) => centers[i]!;

    return (
        <dialog
            ref={dialog}
            className="branch-dialog"
            aria-labelledby="branch-title"
            onClose={close}
            onClick={(e) => {
                if (e.target === dialog.current) dialog.current?.close();
            }}
        >
            <header>
                <h2 id="branch-title">
                    <BranchIcon /> Branches <small>{rows.length}</small>
                </h2>
                <button autoFocus aria-label="Close branch graph" onClick={() => dialog.current?.close()}>
                    ×
                </button>
            </header>
            {selected ? (
                <section className="branch-confirm" aria-labelledby="delete-branch-title">
                    <h3 id="delete-branch-title">Delete {selected.name}?</h3>
                    <p>
                        This ends its running sessions and permanently removes its saved disk from this browser. Its
                        other branches keep their files.
                    </p>
                    {error && <p role="alert">{error}</p>}
                    <div>
                        <button ref={cancel} onClick={() => select(undefined)} disabled={busy}>
                            Cancel
                        </button>
                        <button className="branch-delete" disabled={busy} onClick={() => void confirm(selected)}>
                            {busy ? "Deleting…" : "Delete branch"}
                        </button>
                    </div>
                </section>
            ) : (
                <div className="max-h-[min(62vh,540px)] overflow-auto px-4 py-1">
                    <div className="branch-tree">
                        <svg aria-hidden="true" width={w} height={totalHeight}>
                            {rows.map((n, i) => {
                                const p = n.parent ? index.get(n.parent) : undefined;
                                if (p === undefined) return null;
                                return (
                                    <path
                                        key={n.id}
                                        d={`M ${x(p)} ${y(p)} C ${x(p)} ${y(p) + 26}, ${x(i)} ${y(p) + 18}, ${x(i)} ${y(p) + 42} V ${y(i)}`}
                                        fill="none"
                                        stroke={palette[lanes[i]! % palette.length]}
                                        strokeWidth="2"
                                    />
                                );
                            })}
                            {rows.map((n, i) => (
                                <circle
                                    key={n.id}
                                    cx={x(i)}
                                    cy={y(i)}
                                    r={n.id === id ? 6 : 4}
                                    fill="#101013"
                                    stroke={palette[lanes[i]! % palette.length]}
                                    strokeWidth="2"
                                />
                            ))}
                        </svg>
                        <ol>
                            {rows.map((n, i) => {
                                const url = branchUrl(n);
                                return (
                                    <li key={n.id} style={{ height: heights[i] }}>
                                        <div>
                                            {url && !n.deletion ? (
                                                <a href={url} target="_blank" rel="noopener noreferrer">
                                                    {n.name}
                                                </a>
                                            ) : (
                                                <strong title="Reopen this sandbox from its original link to enable navigation">
                                                    {n.name}
                                                </strong>
                                            )}
                                            {n.id === id && <em>Current</em>}
                                            {n.parent && url && (
                                                <button
                                                    className="branch-remove"
                                                    type="button"
                                                    aria-label={"Delete " + n.name}
                                                    title={"Delete " + n.name}
                                                    onClick={() => {
                                                        setError("");
                                                        select(n);
                                                    }}
                                                >
                                                    <svg
                                                        aria-hidden="true"
                                                        width="15"
                                                        height="15"
                                                        viewBox="0 0 24 24"
                                                        fill="none"
                                                        stroke="currentColor"
                                                        strokeWidth="1.6"
                                                    >
                                                        <path d="M3 6h18M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7" />
                                                    </svg>
                                                </button>
                                            )}
                                        </div>
                                        {n.description && (
                                            <span className="branch-note" title={n.description}>
                                                {n.description}
                                            </span>
                                        )}
                                        {n.created ? (
                                            <time dateTime={new Date(n.created).toISOString()}>
                                                {new Date(n.created).toLocaleString(undefined, {
                                                    dateStyle: "medium",
                                                    timeStyle: "short",
                                                })}
                                            </time>
                                        ) : (
                                            <span>Creation date unavailable</span>
                                        )}
                                        {n.parent && (
                                            <span className="sr-only">
                                                Branched from {rows[index.get(n.parent)!]?.name}
                                            </span>
                                        )}
                                    </li>
                                );
                            })}
                        </ol>
                    </div>
                </div>
            )}
        </dialog>
    );
}
