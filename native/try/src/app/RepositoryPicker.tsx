// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState, type MouseEvent } from "react";
import { rememberRepository, repositoryHistory, type RepositoryVisit } from "../sandbox/repository-history.ts";

function onBackdrop(event: MouseEvent<HTMLDialogElement>) {
    if (event.target !== event.currentTarget) return false;
    const bounds = event.currentTarget.getBoundingClientRect();
    return event.clientX < bounds.left || event.clientX >= bounds.right ||
        event.clientY < bounds.top || event.clientY >= bounds.bottom;
}

export function RepositoryPicker() {
    const dialog = useRef<HTMLDialogElement>(null);
    const pressedBackdrop = useRef(false);
    const input = useRef<HTMLDivElement>(null);
    const [rows, setRows] = useState<RepositoryVisit[]>([]);
    const [query, setQuery] = useState("");
    const [active, select] = useState(0);
    const results = rows.filter((row) =>
        [row.slug, row.name, row.branch].join(" ").toLowerCase().includes(
            query
                .trim()
                .replace(/^https:\/\//i, "")
                .toLowerCase(),
        ),
    );
    useEffect(() => {
        function open() {
            setRows(repositoryHistory());
            if (input.current) input.current.textContent = "";
            setQuery("");
            select(0);
            dialog.current?.showModal();
            input.current?.focus();
        }
        document.addEventListener("try-repositories", open);
        return () => document.removeEventListener("try-repositories", open);
    }, []);
    function launch(row: RepositoryVisit, fresh = false) {
        if (row.link && !fresh) rememberRepository({ ...row, time: Date.now() });
        dialog.current?.close();
        document.dispatchEvent(new CustomEvent("try-launch-repository", { detail: fresh ? { ...row, link: undefined } : row }));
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
                <div
                    ref={input}
                    className="repo-filter"
                    contentEditable="plaintext-only"
                    inputMode="search"
                    enterKeyHint="search"
                    autoCorrect="off"
                    autoCapitalize="none"
                    spellCheck={false}
                    {...{ writingsuggestions: "false" }}
                    role="combobox"
                    aria-label="Filter recent repositories"
                    aria-placeholder="Find a repository…"
                    data-empty={query.length === 0}
                    aria-controls="repo-results"
                    aria-expanded="true"
                    aria-autocomplete="list"
                    aria-activedescendant={results[active] ? "repo-" + active : undefined}
                    onInput={(e) => {
                        const field = e.currentTarget;
                        const text = field.innerText.replace(/[\r\n]+/g, " ").trimEnd();
                        if (/[\r\n]/.test(field.innerText)) {
                            field.textContent = text;
                            const range = document.createRange();
                            range.selectNodeContents(field);
                            range.collapse(false);
                            const selection = window.getSelection();
                            selection?.removeAllRanges();
                            selection?.addRange(range);
                        }
                        setQuery(text);
                        select(0);
                    }}
                    onKeyDown={(e) => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === "Enter") {
                            e.preventDefault();
                            if (results[active]) launch(results[active]);
                            return;
                        }
                        if (!results.length) return;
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
                        key={r.link || r.slug}
                        id={"repo-" + i}
                        role="option"
                        aria-selected={i === active}
                        onMouseMove={() => select(i)}
                        onClick={() => launch(r)}
                    >
                        <strong>{r.slug.split("/").at(-1)}</strong>
                        <span>https://{r.slug}</span>
                        {r.link && <small>{[r.name || r.link.slice(0, 8), r.branch, r.distro, r.mode,
                            r.time ? new Date(r.time).toLocaleString() : undefined].filter(Boolean).join(" · ")}</small>}
                    </li>
                ))}
            </ul>
            {results[active]?.link && <footer className="repo-actions">
                <button onClick={() => launch(results[active]!)}>Resume workspace</button>
                <button onClick={() => launch(results[active]!, true)}>Open fresh</button>
            </footer>}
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
