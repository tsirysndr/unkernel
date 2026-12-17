// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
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
    const field = useRef<HTMLDivElement>(null);
    const list = useRef<HTMLDivElement>(null);
    const [open, setOpen] = useState(false);
    const [query, setQuery] = useState("");
    const [active, setActive] = useState(value);
    const names = options.filter(name => display(name).toLowerCase().includes(query.trim().toLowerCase()));
    const current = names.includes(active) ? active : names[0];
    function show() {
        if (open || disabled) return;
        if (field.current) field.current.textContent = "";
        setQuery("");
        setActive(value);
        setOpen(true);
    }
    function select(name: string) {
        setOpen(false);
        choose(name);
    }
    const selectedText = display(value);
    useLayoutEffect(() => {
        if (!open && field.current) field.current.textContent = selectedText;
    }, [open, selectedText]);
    useEffect(() => {
        if (disabled) setOpen(false);
    }, [disabled]);
    useEffect(() => {
        if (open) list.current?.querySelector('[data-active="true"]')?.scrollIntoView({ block: "nearest" });
    }, [open, current]);
    return (
        <div className="grid gap-1">
            <span id={id + "-label"} onClick={() => { if (!disabled) field.current?.focus(); }}>{label}</span>
            <div
                ref={field}
                id={id}
                role="combobox"
                contentEditable={disabled ? false : "plaintext-only"}
                inputMode="search"
                enterKeyHint="search"
                className="service-filter"
                autoCorrect="off"
                autoCapitalize="none"
                {...{ writingsuggestions: "false" }}
                spellCheck={false}
                aria-labelledby={id + "-label"}
                aria-placeholder={placeholder}
                data-empty={open ? !query : !selectedText}
                tabIndex={disabled ? -1 : 0}
                aria-disabled={disabled}
                aria-expanded={open}
                aria-controls={open ? id + "-list" : undefined}
                aria-autocomplete="list"
                aria-activedescendant={open && current ? id + "-" + names.indexOf(current) : undefined}
                onFocus={show}
                onClick={show}
                onBlur={() => setOpen(false)}
                onBeforeInput={() => { if (!open) show(); }}
                onInput={(e) => {
                    const el = e.currentTarget;
                    const text = el.innerText.replace(/[\r\n]+/g, " ");
                    if (text !== el.innerText) {
                        el.textContent = text;
                        window.getSelection()?.collapse(el, el.childNodes.length);
                    }
                    setQuery(text);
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
                    if (e.key === "Enter") {
                        e.preventDefault();
                        if (!open) show();
                        else if (current) select(current);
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
