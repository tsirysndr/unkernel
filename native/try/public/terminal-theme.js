// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { fontSettings } from "./terminal-fonts.js";
import { palettes } from "./terminal-palettes.js";

const key = "unkernel.try.terminal-theme";
const original = "Unkernel";
const favorites = ["Dracula", "Catppuccin Mocha", "Nord", "TokyoNight", "Gruvbox Dark", "Kanagawa Wave", "Atom One Light"];
const names = [original, ...new Set([...favorites.filter(name => Object.hasOwn(palettes, name)), ...Object.keys(palettes)])];
let selected = original;
try { selected = localStorage.getItem(key) || original; } catch {}
const style = document.createElement("style");
document.head.append(style);

// Use an opaque sRGB color for both the strip and the browser theme-color.
function blend(bg, fg, amount) {
    const channels = [1, 3, 5].map(i => {
        const a = parseInt(bg.slice(i, i + 2), 16);
        const b = parseInt(fg.slice(i, i + 2), 16);
        return Math.round(a + (b - a) * amount);
    });
    return "rgb(" + channels.join(", ") + ")";
}

function apply(name) {
    selected = Object.hasOwn(palettes, name) ? name : original;
    style.textContent = "";
    if (selected !== original) {
        const [bg, fg, cursor, selection, ...colors] = palettes[selected].split(" ");
        const ansi = colors.map((color, index) => "--term-color-" + index + ":" + color).join(";");
        style.textContent = `:root {
            --chrome-bg:${bg}; --chrome-fg:${fg}; --chrome-strip:${blend(bg, fg, 0.12)};
            --chrome-hover:${blend(bg, fg, 0.20)}; --chrome-muted:${blend(bg, fg, 0.76)};
        } :root #try .wterm {--term-bg:${bg};--term-fg:${fg};--term-cursor:${cursor};--term-selection-bg:${selection};${ansi}}`;
    }
    document.dispatchEvent(new Event("sandbox-theme-applied"));
}
apply(selected);
window.addEventListener("storage", event => {
    if (event.key === key || event.key === null) apply(event.newValue || original);
});

export function addThemePicker(strip) {
    const trigger = document.createElement("button");
    trigger.className = "sandbox-theme-trigger";
    trigger.type = "button";
    trigger.title = "Terminal settings";
    trigger.setAttribute("aria-label", trigger.title);
    trigger.setAttribute("aria-haspopup", "dialog");
    trigger.setAttribute("aria-expanded", "false");
    trigger.innerHTML = '<svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><path d="M12 3a9 9 0 1 0 0 18c2 0 2.7-1.7 1.6-3.1-.9-1.2-.2-2.9 1.4-2.9h2.4c2.1 0 3.6-1.6 3.6-3.7C21 6.9 17 3 12 3Z"/><g fill="currentColor" stroke="none"><circle cx="7.5" cy="11" r="1.1"/><circle cx="10" cy="7.5" r="1.1"/><circle cx="14" cy="7.5" r="1.1"/><circle cx="17" cy="10.5" r="1.1"/></g></svg>';
    const panel = document.createElement("div");
    panel.className = "sandbox-themes";
    panel.hidden = true;
    panel.setAttribute("role", "dialog");
    panel.setAttribute("aria-label", trigger.title);
    panel.innerHTML = '<strong>Terminal themes</strong><small class="theme-count"></small><input type="search" aria-label="Filter terminal themes" placeholder="Filter themes…"><div class="theme-choices"></div>';
    const search = panel.querySelector("input"), choices = panel.querySelector(".theme-choices");
    panel.querySelector(".theme-count").textContent = Object.keys(palettes).length.toLocaleString() + " Ghostty presets";
    const views = document.createElement("div");
    views.className = "terminal-settings-views";
    views.innerHTML = '<button type="button" aria-pressed="true">Themes</button><button type="button" aria-pressed="false">Fonts</button>';
    const [themes, fonts] = views.querySelectorAll("button");
    const fontView = fontSettings();
    fontView.hidden = true;
    panel.prepend(views);
    panel.append(fontView);
    themes.onclick = fonts.onclick = event => {
        const choosingFont = event.currentTarget === fonts;
        themes.setAttribute("aria-pressed", String(!choosingFont));
        fonts.setAttribute("aria-pressed", String(choosingFont));
        for (const el of [panel.querySelector("strong"), panel.querySelector(".theme-count"), search, choices])
            el.hidden = choosingFont;
        fontView.hidden = !choosingFont;
        (choosingFont ? fontView.querySelector("select") : search).focus();
    };
    strip.append(trigger, panel);
    let limit = 48;
    function close() {
        panel.hidden = true;
        trigger.setAttribute("aria-expanded", "false");
    }
    function render() {
        choices.replaceChildren();
        const matches = names.filter(n => n.toLowerCase().includes(search.value.trim().toLowerCase()));
        for (const name of matches.slice(0, limit)) {
            const item = document.createElement("button");
            item.type = "button";
            item.setAttribute("aria-pressed", String(name === selected));
            item.textContent = name;
            const preview = document.createElement("span");
            preview.className = "theme-preview";
            preview.setAttribute("aria-hidden", "true");
            const colors = palettes[name]?.split(" ");
            for (const color of colors ? [colors[0], ...colors.slice(5,10)] : ["#000","#ff6166","#45d483","#f5a524","#52a8ff","#c472fb"]) {
                const swatch = document.createElement("i");
                swatch.style.backgroundColor = color;
                preview.append(swatch);
            }
            item.append(preview);
            item.onclick = () => {
                try { localStorage.setItem(key, name); } catch {}
                apply(name);
                for (const frame of document.querySelectorAll("iframe.sandbox-guest-frame")) {
                    frame.contentWindow?.postMessage({terminalTheme:name}, location.origin);
                }
                close();
                trigger.focus();
            };
            choices.append(item);
        }
        if (matches.length > limit) {
            const more = document.createElement("button");
            more.type = "button";
            more.textContent = "Show more themes";
            more.onclick = () => {
                const next = limit;
                limit += 48;
                render();
                choices.children[next]?.focus();
            };
            choices.append(more);
        }
        if (!choices.childElementCount) choices.textContent = "No matching themes";
    }
    trigger.onclick = () => {
        if (!panel.hidden) { close(); return; }
        strip.dispatchEvent(new Event("dismiss-os-picker"));
        search.value = "";
        limit = 48;
        render();
        panel.hidden = false;
        trigger.setAttribute("aria-expanded", "true");
        (fontView.hidden ? search : fontView.querySelector("select")).focus();
    };
    search.oninput = () => { limit = 48; render(); };
    document.addEventListener("sandbox-theme-applied", () => { if (!panel.hidden) render(); });
    document.addEventListener("pointerdown", event => { if (!panel.contains(event.target) && !trigger.contains(event.target)) close(); });
    document.addEventListener("keydown", event => {
        if (event.key === "Escape" && !panel.hidden) { close(); trigger.focus(); }
    });
    window.addEventListener("blur", close);
}
if (window !== window.top) window.addEventListener("message", event => {
    if (event.origin === location.origin && event.source === window.parent && names.includes(event.data?.terminalTheme))
        apply(event.data.terminalTheme);
});
