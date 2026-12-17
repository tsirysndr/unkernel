// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useId, useRef, useState } from "react";
import { clientBundle, clients, services, unavailableServices } from "./catalog.ts";

const groups = [
    { label: "Background services", names: [...services.map((service) => service.name), ...Object.keys(unavailableServices)].sort() },
    { label: "Database clients", names: [clientBundle, "DuckDB", ...clients] },
];

export function ServicePicker({
    value,
    disabled,
    choose,
}: {
    value: string;
    disabled: boolean;
    choose: (name: string) => void;
}) {
    const id = useId();
    const list = useRef<HTMLDivElement>(null);
    const [open, setOpen] = useState(false);
    const [query, setQuery] = useState("");
    const [active, setActive] = useState(value);
    const matches = groups.map((group) => ({
        ...group,
        names: group.names.filter((name) => name.toLowerCase().includes(query.trim().toLowerCase())),
    }));
    const names = matches.flatMap((group) => group.names);
    const current = names.includes(active) ? active : names[0];
    function show() {
        if (open) return;
        setQuery("");
        setActive(value);
        setOpen(true);
    }
    function select(name: string) {
        setOpen(false);
        choose(name);
    }
    useEffect(() => {
        if (open) list.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: "nearest" });
    }, [open, current]);
    return (
        <div className="grid gap-1">
            <label htmlFor={id}>Service or client</label>
            <input
                id={id}
                role="combobox"
                type="text"
                className="service-filter"
                autoComplete="off"
                spellCheck={false}
                placeholder="Search services and clients…"
                disabled={disabled}
                value={open ? query : value}
                aria-expanded={open}
                aria-controls={open ? id + "-list" : undefined}
                aria-autocomplete="list"
                aria-activedescendant={open && current ? id + "-" + names.indexOf(current) : undefined}
                onFocus={show}
                onClick={show}
                onBlur={() => setOpen(false)}
                onChange={(e) => {
                    setQuery(e.target.value);
                    setActive("");
                    setOpen(true);
                }}
                onKeyDown={(e) => {
                    if (e.nativeEvent.isComposing) return;
                    if (e.key === "Escape" && open) {
                        e.preventDefault();
                        e.stopPropagation();
                        setOpen(false);
                        return;
                    }
                    if (e.key === "Enter" && open) {
                        e.preventDefault();
                        if (current) select(current);
                        return;
                    }
                    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
                    e.preventDefault();
                    if (!open) {
                        show();
                        return;
                    }
                    if (names.length)
                        setActive(
                            names[
                                (names.indexOf(current!) + (e.key === "ArrowDown" ? 1 : names.length - 1)) %
                                    names.length
                            ]!,
                        );
                }}
            />
            {open && (
                <div
                    className="service-results"
                    ref={list}
                    role="listbox"
                    aria-label="Services and clients"
                    id={id + "-list"}
                >
                    {matches
                        .filter((group) => group.names.length)
                        .map((group) => (
                            <div key={group.label} role="group" aria-label={group.label}>
                                <small aria-hidden="true">{group.label}</small>
                                {group.names.map((name) => (
                                    <div
                                        role="option"
                                        id={id + "-" + names.indexOf(name)}
                                        key={name}
                                        aria-selected={name === value}
                                        data-active={name === current}
                                        onMouseDown={(e) => e.preventDefault()}
                                        onClick={() => select(name)}
                                    >
                                        {name}
                                    </div>
                                ))}
                            </div>
                        ))}
                    {!names.length && <div role="status">No matching services or clients.</div>}
                </div>
            )}
        </div>
    );
}
