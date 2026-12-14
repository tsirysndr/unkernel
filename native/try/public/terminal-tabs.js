// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The OS picker creates a guest document. Shell tabs share its running kernel.
// Keep the original guest in place so its address and branch opener remain valid.
import { addThemePicker } from "./terminal-theme.js";

if (window === window.top) mountTabs();

function mountTabs() {
    const root = document.getElementById("root");
    const strip = document.createElement("div");
    strip.className = "sandbox-tabs";
    strip.innerHTML = `
      <div class="sandbox-tab-list" role="tablist" aria-label="Sandbox terminals"></div>
      <button class="sandbox-add" type="button" aria-label="New terminal in this sandbox" title="New terminal in this sandbox">+</button>
      <button class="sandbox-picker" type="button" aria-haspopup="dialog" aria-expanded="false" aria-label="Choose an operating system" title="Choose an operating system">
        <svg aria-hidden="true" width="16" height="16" viewBox="0 0 16 16"><path d="m4 6 4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.6"/></svg>
      </button>
      <div class="sandbox-os-list" role="dialog" aria-label="New sandbox" hidden>
        <strong>New sandbox</strong><div class="sandbox-options"></div>
      </div>
      <button class="sandbox-tools-trigger sandbox-picker" type="button" aria-label="AI coding tools" title="AI coding tools" aria-haspopup="dialog" aria-controls="sandbox-tools" aria-expanded="false" hidden>
        <svg aria-hidden="true" width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"><path d="m10 5 2.1 5.9L18 13l-5.9 2.1L10 21l-2.1-5.9L2 13l5.9-2.1zM18 2l1.1 3L22 6l-2.9 1.1L18 10l-1.1-2.9L14 6l2.9-1z"/></svg>
      </button>
      <div id="sandbox-tools" class="sandbox-os-list" role="dialog" aria-label="AI coding tools" hidden>
        <strong>AI coding tools</strong><div class="sandbox-options"></div>
      </div>`;
    root.before(strip);
    document.body.classList.add("has-sandbox-tabs");
    const syncWindowColor = () => {
        document.querySelector('meta[name="theme-color"]').content = getComputedStyle(strip).backgroundColor;
    };
    syncWindowColor();
    window.addEventListener("pageshow", syncWindowColor);
    document.addEventListener("sandbox-theme-applied", syncWindowColor);
    const list = strip.querySelector(".sandbox-tab-list");
    const add = strip.querySelector(".sandbox-add");
    const picker = strip.querySelector(".sandbox-picker");
    const popup = strip.querySelector(".sandbox-os-list");
    const options = strip.querySelector(".sandbox-options");
    const toolsButton = strip.querySelector(".sandbox-tools-trigger");
    const toolsPanel = strip.querySelector("#sandbox-tools");
    const toolsList = toolsPanel.querySelector(".sandbox-options");
    const titles = {debian:"Debian", alpine:"Alpine", arch:"Arch Linux", fedora:"Fedora", gentoo:"Gentoo", nixos:"NixOS", slackware:"Slackware", ubuntu:"Ubuntu", freebsd:"FreeBSD", netbsd:"NetBSD", openbsd:"OpenBSD", opensuse:"openSUSE"};
    let active, sequence = 0;
    const tabs = [];
    const counts = new Map();

    function dismiss() {
        toolsPanel.hidden = true;
        toolsButton.setAttribute("aria-expanded", "false");
        popup.hidden = true;
        picker.setAttribute("aria-expanded", "false");
    }

    strip.addEventListener("dismiss-os-picker", dismiss);
    addThemePicker(strip);

    const guestDocument = pane => pane === root ? document : pane.contentDocument;
    function updateAdd() {
        const state = guestDocument(active.pane)?.documentElement.dataset;
        add.disabled = state?.shellTabs !== "ready";
        toolsButton.hidden = !state?.codingTools;
        toolsButton.disabled = add.disabled;
    }
    window.addEventListener("sandbox-shell-availability", () => { if (active) updateAdd(); });

    function select(tab, focus) {
        active = tab;
        for (const item of tabs) {
            const selected = item === tab;
            item.button.setAttribute("aria-selected", String(selected));
            item.button.tabIndex = selected ? 0 : -1;
            const visibleGuest = item.pane === tab.pane;
            item.pane.inert = !visibleGuest;
            item.pane.classList.toggle("sandbox-inactive", !visibleGuest);
            if (item.shell) {
                item.shell.inert = !selected;
                item.shell.classList.toggle("sandbox-inactive", !selected);
            }
        }
        const consoleEl = guestDocument(tab.pane)?.getElementById("try-term");
        if (consoleEl) {
            consoleEl.inert = Boolean(tab.shell);
            consoleEl.classList.toggle("sandbox-inactive", Boolean(tab.shell));
        }
        updateAdd();
        dismiss();
        tab.button.scrollIntoView({block:"nearest", inline:"nearest"});
        if (focus) tab.button.focus({preventScroll:true});
    }

    function create(os, primary = false, ownerPane = null, tool = null) {
        const number = (counts.get(os) || 0) + 1;
        counts.set(os, number);
        const label = tool || (titles[os] || os) + (number > 1 ? " " + number : "");
        const pane = ownerPane || (primary ? root : document.createElement("iframe"));
        if (!primary && !ownerPane) {
            const url = new URL(location.pathname, location.origin);
            url.searchParams.set("try", "1");
            url.searchParams.set("distro", os);
            pane.className = "sandbox-guest-frame";
            pane.title = label + " terminal";
            pane.allow = "cross-origin-isolated; clipboard-write; fullscreen";
            pane.src = url.href;
            document.body.append(pane);
        }
        const doc = guestDocument(pane);
        const sourcePid = (active?.shell || doc?.getElementById("try-term"))?.dataset.shellPid;
        const shell = ownerPane ? doc.createElement("div") : null;
        const lifetime = shell ? new AbortController() : null;
        const id = ++sequence;
        if (shell) {
            shell.className = "sandbox-shell";
            shell.id = "sandbox-shell-" + id;
            doc.getElementById("try-terminal-pane").append(shell);
        }
        const group = document.createElement("div");
        group.className = "sandbox-tab";
        const button = document.createElement("button");
        button.type = "button";
        button.setAttribute("role", "tab");
        button.id = "sandbox-tab-" + id;
        if (!pane.id) pane.id = "sandbox-pane-" + id;
        button.setAttribute("aria-controls", shell && pane === root ? shell.id : pane.id);
        if (!shell) pane.setAttribute("aria-labelledby", button.id);
        const glyph = document.createElement("span");
        glyph.className = "sandbox-shell-icon";
        glyph.setAttribute("aria-hidden", "true");
        glyph.textContent = "›_";
        button.append(glyph, document.createTextNode(label));
        group.append(button);
        const tab = {os, button, pane, shell};
        tabs.push(tab);
        button.onclick = () => {
            select(tab, false);
            const terminal = shell || guestDocument(pane)?.getElementById("try-term");
            terminal?.querySelector("textarea")?.focus({preventScroll:true});
        };
        button.onkeydown = event => {
            const i = tabs.indexOf(tab);
            const next = {ArrowLeft:(i+tabs.length-1)%tabs.length, ArrowRight:(i+1)%tabs.length, Home:0, End:tabs.length-1}[event.key];
            if (next !== undefined) { event.preventDefault(); select(tabs[next], true); }
        };
        if (!primary) {
            const close = document.createElement("button");
            close.className = "sandbox-tab-close";
            close.type = "button";
            close.textContent = "×";
            close.title = "Close " + label;
            close.setAttribute("aria-label", close.title);
            close.onclick = () => {
                const i = tabs.indexOf(tab);
                tabs.splice(i, 1);
                if (active === tab) select(tabs[i] || tabs[i-1], true);
                lifetime?.abort();
                shell?.remove();
                if (pane !== root && !tabs.some(other => other.pane === pane)) pane.remove();
                group.remove();
            };
            group.append(close);
        }
        list.append(group);
        select(tab, !primary);
        if (shell) doc.dispatchEvent(new CustomEvent("sandbox-open-shell", {
            detail: {element:shell, signal:lifetime.signal, tool, sourcePid},
        }));
    }

    create(new URLSearchParams(location.search).get("distro") || "debian", true);
    add.onclick = () => create(active.os, false, active.pane);
    toolsButton.onclick = () => {
        if (!toolsPanel.hidden) { dismiss(); return; }
        dismiss();
        const tools = JSON.parse(guestDocument(active.pane).documentElement.dataset.codingTools);
        toolsList.replaceChildren(...tools.map(tool => {
            const item = document.createElement("button");
            item.type = "button";
            item.textContent = tool;
            item.onclick = () => create(active.os, false, active.pane, tool);
            return item;
        }));
        toolsPanel.hidden = false;
        toolsButton.setAttribute("aria-expanded", "true");
        toolsList.firstElementChild?.focus();
    };
    let loaded = false;
    picker.onclick = async () => {
        if (!popup.hidden) { dismiss(); return; }
        dismiss();
        popup.hidden = false;
        picker.setAttribute("aria-expanded", "true");
        // Align with the chevron even when the tab list overflows on mobile.
        popup.style.left = Math.max(4, Math.min(picker.offsetLeft, strip.clientWidth-popup.offsetWidth-4)) + "px";
        if (!loaded) {
            options.textContent = "Loading…";
            try {
                const reply = await fetch(new URL("guests.json", location.href), {cache:"no-cache"});
                if (!reply.ok) throw Error();
                const catalog = await reply.json();
                options.replaceChildren();
                for (const os of Object.keys(catalog)) {
                    const item = document.createElement("button");
                    item.type = "button";
                    item.textContent = titles[os] || os;
                    item.onclick = () => create(os);
                    options.append(item);
                }
                loaded = true;
            } catch { options.textContent = "Couldn’t load operating systems. Reopen to retry."; }
        }
        if (!popup.hidden) options.querySelector("button")?.focus();
    };
    toolsPanel.onkeydown = popup.onkeydown = event => {
        const items = [...event.currentTarget.querySelectorAll("button")];
        const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
        if (items.length && step) {
            event.preventDefault();
            items[(items.indexOf(document.activeElement)+step+items.length)%items.length].focus();
        }
    };
    document.addEventListener("keydown", event => {
        if (event.key === "Escape" && !toolsPanel.hidden) { dismiss(); toolsButton.focus(); }
        if (event.key === "Escape" && !popup.hidden) { dismiss(); picker.focus(); }
    });
    document.addEventListener("pointerdown", event => { if (!strip.contains(event.target)) dismiss(); });
    window.addEventListener("blur", dismiss);
}
