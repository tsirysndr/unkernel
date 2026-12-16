// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState, type MouseEvent } from "react";
import { repositoryHistory, type RepositoryVisit } from "../sandbox/repository-history.ts";

function onBackdrop(event: MouseEvent<HTMLDialogElement>) {
    if (event.target !== event.currentTarget) return false;
    const bounds = event.currentTarget.getBoundingClientRect();
    return event.clientX < bounds.left || event.clientX >= bounds.right ||
        event.clientY < bounds.top || event.clientY >= bounds.bottom;
}

export function RepositoryPicker() {
    const dialog = useRef<HTMLDialogElement>(null);
    const pressedBackdrop = useRef(false);
    const input = useRef<HTMLInputElement>(null);
    const [rows, setRows] = useState<RepositoryVisit[]>([]);
    const [query, setQuery] = useState("");
    const [active, select] = useState(0);
    const results = rows.filter((row) =>
        row.slug.toLowerCase().includes(
            query
                .trim()
                .replace(/^https:\/\//i, "")
                .toLowerCase(),
        ),
    );
    useEffect(() => {
        function open() {
            setRows(repositoryHistory());
            setQuery("");
            select(0);
            dialog.current?.showModal();
            input.current?.focus();
        }
        document.addEventListener("try-repositories", open);
        return () => document.removeEventListener("try-repositories", open);
    }, []);
    function launch(row: RepositoryVisit) {
        dialog.current?.close();
        document.dispatchEvent(new CustomEvent("try-launch-repository", { detail: row }));
    }
    useEffect(() => {
        dialog.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
    }, [active]);
    return (
        <dialog
            ref={dialog}
            className="repo-picker"
            aria-label="Recent repositories"
            onPointerDown={(event) => { pressedBackdrop.current = onBackdrop(event); }}
            onClick={(event) => {
                if (pressedBackdrop.current && onBackdrop(event)) event.currentTarget.close();
                pressedBackdrop.current = false;
            }}
        >
            <div className="repo-search">
                <svg
                    aria-hidden="true"
                    viewBox="0 0 24 24"
                    width="18"
                    fill="none"
                    stroke="currentColor"
                    strokeWidth="1.7"
                >
                    <circle cx="10" cy="10" r="6.5" />
                    <path d="m15 15 5 5" />
                </svg>
                <input
                    ref={input}
                    type="search"
                    name="repository-filter"
                    autoComplete="off"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    {...{ writingsuggestions: "false" }}
                    role="combobox"
                    aria-label="Filter recent repositories"
                    placeholder="Find a repository…"
                    aria-controls="repo-results"
                    aria-expanded="true"
                    aria-autocomplete="list"
                    aria-activedescendant={results[active] ? "repo-" + active : undefined}
                    value={query}
                    onChange={(e) => {
                        setQuery(e.target.value);
                        select(0);
                    }}
                    onKeyDown={(e) => {
                        if (!results.length || e.nativeEvent.isComposing) return;
                        if (e.key === "Enter") {
                            e.preventDefault();
                            launch(results[active]!);
                        }
                        if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                            e.preventDefault();
                            select((active + (e.key === "ArrowDown" ? 1 : -1) + results.length) % results.length);
                        }
                    }}
                />
                <button onClick={() => dialog.current?.close()} aria-label="Close repository picker">
                    Esc
                </button>
            </div>
            <ul id="repo-results" role="listbox" aria-label="Repositories">
                {results.map((r, i) => (
                    <li
                        key={r.slug}
                        id={"repo-" + i}
                        role="option"
                        aria-selected={i === active}
                        onMouseMove={() => select(i)}
                        onClick={() => launch(r)}
                    >
                        <strong>{r.slug.split("/").at(-1)}</strong>
                        <span>https://{r.slug}</span>
                    </li>
                ))}
            </ul>
            {!results.length && (
                <p role="status">
                    {rows.length
                        ? "No matching repositories."
                        : "Open a repository with the browser extension to see it here."}
                </p>
            )}
        </dialog>
    );
}
