// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
const fonts = {
    "System monospace": null,
    "Anonymous Pro": "anonymous-pro",
    "Cousine": "cousine",
    "Fira Code": "fira-code",
    "Geist Mono": "geist-mono",
    "IBM Plex Mono": "ibm-plex-mono",
    "Inconsolata": "inconsolata",
    "Iosevka": "/fonts/Iosevka-Regular.woff2",
    "JetBrains Mono": "jetbrains-mono",
    "Roboto Mono": "roboto-mono",
    "Source Code Pro": "source-code-pro",
    "Space Mono": "/fonts/SpaceMono-Regular.woff2",
    "Ubuntu Mono": "ubuntu-mono",
    "FiraCode Nerd Font Mono": "fira-nerd",
    "Hack Nerd Font Mono": "hack-nerd",
    "JetBrainsMono Nerd Font Mono": "jetbrains-nerd",
};
const key = "unkernel.try.terminal-font";
const sizeKey = "unkernel.try.terminal-font-size";
const minSize = 10, maxSize = 32, defaultSize = 16;
let fontSize = defaultSize;
function applySize(value) {
    const px = Number(value);
    fontSize = Number.isInteger(px) && px >= minSize && px <= maxSize ? px : defaultSize;
    document.documentElement.style.setProperty("--sandbox-font-size", fontSize + "px");
    document.documentElement.style.setProperty("--sandbox-row-height", Math.round(fontSize * 1.2) + "px");
    document.dispatchEvent(new Event("sandbox-font-size-changed"));
    document.dispatchEvent(new Event("sandbox-font-loaded"));
}
const system = "System monospace";
const fallback = 'ui-monospace, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace';
const symbols = "Try Nerd Symbols";
const css = document.createElement("style");
function face(name, file) {
    const url = file.startsWith("/") ? file : new URL("./fonts/" + file + ".woff2", import.meta.url).href;
    return `@font-face {font-family:"${name}";src:url("${url}") format("woff2");font-display:swap;}`;
}
css.textContent = face(symbols, "symbols-nerd") + Object.entries(fonts)
    .filter(([, file]) => file)
    .map(([name, file]) => face("Try " + name, file)).join("\n");
document.head.append(css);
const current = document.createElement("style");
document.head.append(current);
let selected = system;
function apply(name) {
    selected = Object.hasOwn(fonts, name) ? name : system;
    const family = selected === system ? fallback : `"Try ${selected}", "${symbols}", ${fallback}`;
    current.textContent = `:root #try .wterm {--term-font-family:${family}} .terminal-font-sample {font-family:${family}}`;
    document.dispatchEvent(new Event("sandbox-font-changed"));
    const fit = () => document.dispatchEvent(new Event("sandbox-font-loaded"));
    if (selected === system) fit();
    else document.fonts.load('16px "Try ' + selected + '"').then(fit, fit);
}
let saved;
try { saved = localStorage.getItem(key); applySize(localStorage.getItem(sizeKey)); } catch {}
apply(saved);
window.addEventListener("storage", e => {
    if (e.key === key || e.key === null) apply(e.newValue);
    if (e.key === sizeKey || e.key === null) applySize(e.newValue);
});
window.addEventListener("message", e => {
    if (window === window.top || e.origin !== location.origin || e.source !== window.parent) return;
    if (e.data?.terminalFontSize !== undefined) applySize(e.data.terminalFontSize);
    if (Object.hasOwn(fonts, e.data?.terminalFont))
        apply(e.data.terminalFont);
});

export function fontSettings() {
    const section = document.createElement("div");
    section.className = "terminal-font-settings";
    const label = document.createElement("label");
    label.textContent = "Terminal font";
    const select = document.createElement("select");
    select.id = "terminal-font-choice";
    label.htmlFor = select.id;
    const regular = document.createElement("optgroup"), nerd = document.createElement("optgroup");
    regular.label = "Monospace"; nerd.label = "Nerd Fonts";
    for (const name of Object.keys(fonts)) {
        (name.includes("Nerd Font") ? nerd : regular).append(new Option(name, name));
    }
    select.append(regular, nerd);
    select.value = selected;
    select.onchange = () => {
        const name = select.value;
        try { localStorage.setItem(key, name); } catch {}
        apply(name);
        for (const frame of document.querySelectorAll("iframe.sandbox-guest-frame"))
            frame.contentWindow?.postMessage({terminalFont:name}, location.origin);
    };
    document.addEventListener("sandbox-font-changed", () => { select.value = selected; });
    const sample = document.createElement("pre");
    sample.className = "terminal-font-sample";
    sample.setAttribute("aria-label", "Font preview");
    sample.textContent = "user@sandbox ~ $ ls\n0O 1Il  {} []  =>  !=\n\uf120  \ue0a0 main  \ue5ff src";
    const sizeLabel = document.createElement("label");
    sizeLabel.className = "terminal-size-label";
    sizeLabel.htmlFor = "terminal-font-size";
    sizeLabel.textContent = "Font size (px)";
    const sizeInput = document.createElement("input");
    sizeInput.type = "number";
    sizeInput.id = sizeLabel.htmlFor;
    sizeInput.min = String(minSize);
    sizeInput.max = String(maxSize);
    sizeInput.required = true;
    const syncSize = () => { sizeInput.value = String(fontSize); };
    syncSize();
    document.addEventListener("sandbox-font-size-changed", syncSize);
    sizeInput.onblur = syncSize;
    sizeInput.oninput = () => {
        if (!sizeInput.validity.valid) return;
        applySize(sizeInput.valueAsNumber);
        try { localStorage.setItem(sizeKey, String(fontSize)); } catch {}
        for (const frame of document.querySelectorAll("iframe.sandbox-guest-frame"))
            frame.contentWindow?.postMessage({terminalFontSize:fontSize}, location.origin);
    };
    sizeLabel.append(sizeInput);
    const selectWrap = document.createElement("div");
    selectWrap.className = "terminal-font-select";
    selectWrap.append(select);
    section.append(label, selectWrap, sizeLabel, sample);
    return section;
}
