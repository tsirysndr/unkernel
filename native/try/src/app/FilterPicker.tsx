// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useId, useRef, useState } from "react";
export function FilterPicker({
    label, options, placeholder, value, disabled, choose, display = value => value,
}: {
    label: string;
    options: readonly string[];
    placeholder: string;
    value: string;
    disabled: boolean;
    choose: (value: string) => void;
    display?: (value: string) => string;
}) {
    const id = useId();
    const list = useRef<HTMLDivElement>(null);
    const [open, setOpen] = useState(false);
    const [query, setQuery] = useState("");
    const [active, setActive] = useState(value);
    const names = options.filter(name => display(name).toLowerCase().includes(query.trim().toLowerCase()));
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
            <label htmlFor={id}>{label}</label>
            <input
                id={id}
                role="combobox"
                type="text"
                className="service-filter"
                autoComplete="off"
                spellCheck={false}
                placeholder={placeholder}
                disabled={disabled}
                value={open ? query : display(value)}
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
                    aria-label={label + " options"}
                    id={id + "-list"}
                >
                    {names.map((name, index) => (
                        <div role="option" id={id + "-" + index} key={name} aria-selected={name === value}
                            data-active={name === current} onMouseDown={e => e.preventDefault()} onClick={() => select(name)}>
                            {display(name)}
                        </div>
                    ))}
                    {!names.length && <div role="status">No matches.</div>}
                </div>
            )}
        </div>
    );
}
