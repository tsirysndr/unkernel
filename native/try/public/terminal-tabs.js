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
      <button type="button" class="sandbox-picker sandbox-cpu" aria-label="Edit sandbox resources" title="Edit sandbox resources" aria-haspopup="dialog" disabled>
        <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"><rect x="5" y="5" width="14" height="14" rx="2"/><path d="M9 9h6v6H9zM9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3"/></svg>
      </button>
      <button type="button" class="sandbox-picker sandbox-dev-trigger" aria-label="Development environments" title="Development environments" aria-expanded="false" aria-controls="sandbox-dev" aria-haspopup="dialog">
        <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6"><path d="m7 7-5 5 5 5m10-10 5 5-5 5m-4-14-3 18"/></svg>
      </button>
      <div id="sandbox-dev" class="sandbox-os-list" role="dialog" aria-label="Development environments" hidden>
        <strong>Development environments</strong><div class="sandbox-options"></div>
      </div>
      <button type="button" class="sandbox-picker sandbox-services" aria-label="Services" aria-haspopup="dialog" title="Services">
        <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65">
          <ellipse cx="12" cy="5.5" rx="8" ry="3.5"/><path d="M4 5.5v13c0 2 3.6 3.5 8 3.5s8-1.5 8-3.5v-13M4 12c0 2 3.6 3.5 8 3.5s8-1.5 8-3.5"/>
        </svg>
      </button>
      <button class="sandbox-tools-trigger sandbox-picker" type="button" aria-label="AI coding tools" title="AI coding tools" aria-haspopup="dialog" aria-controls="sandbox-tools" aria-expanded="false" hidden>
        <svg aria-hidden="true" width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"><path d="m10 5 2.1 5.9L18 13l-5.9 2.1L10 21l-2.1-5.9L2 13l5.9-2.1zM18 2l1.1 3L22 6l-2.9 1.1L18 10l-1.1-2.9L14 6l2.9-1z"/></svg>
      </button>
      <div id="sandbox-tools" class="sandbox-os-list" role="dialog" aria-label="AI coding tools" hidden>
        <strong>AI coding tools</strong><div class="sandbox-options"></div>
      </div>
      <button type="button" class="sandbox-picker sandbox-repos" aria-haspopup="dialog" aria-label="Recent repositories" title="Recent repositories">
        <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.65"><path d="M5 3h14v18H7a2 2 0 0 1-2-2V3Zm0 15a2 2 0 0 1 2-2h12M9 3v7l2-1.5 2 1.5V3"/></svg>
      </button>
      <button type="button" class="sandbox-picker sandbox-folder" aria-label="Mount local folder" title="Mount local folder" aria-haspopup="dialog" hidden>
        <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"><path d="M3 7V5a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V7Z"/></svg>
      </button>`;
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
    const cpu = strip.querySelector(".sandbox-cpu");
    const folder = strip.querySelector(".sandbox-folder");
    const toolsButton = strip.querySelector(".sandbox-tools-trigger");
    const toolsPanel = strip.querySelector("#sandbox-tools");
    const toolsList = toolsPanel.querySelector(".sandbox-options");
    const titles = {debian:"Debian", alpine:"Alpine", arch:"Arch Linux", fedora:"Fedora", gentoo:"Gentoo", nixos:"NixOS", slackware:"Slackware", ubuntu:"Ubuntu", freebsd:"FreeBSD", netbsd:"NetBSD", openbsd:"OpenBSD", opensuse:"openSUSE"};
    let active, sequence = 0;
    const tabs = [];
    const counts = new Map();
    const serviceShellCounts = new WeakMap();

    const devButton = strip.querySelector(".sandbox-dev-trigger");
    const devPanel = strip.querySelector("#sandbox-dev");
    const environments = {
        laravel: ["Laravel", "debian"], rails: ["Ruby on Rails", "debian"],
        symfony: ["Symfony", "debian"], workerd: ["Cloudflare workerd", "debian"], nix: ["Nix · Devbox, devenv, Flox", "nixos"],
    };
    const devOptions = devPanel.querySelector(".sandbox-options");
    function pickVersion(title, values, choose) {
        devPanel.querySelector("strong").textContent = title;
        devOptions.replaceChildren();
        const filter = document.createElement("div");
        filter.contentEditable = "plaintext-only";
        filter.inputMode = "search";
        filter.enterKeyHint = "search";
        filter.spellcheck = false;
        filter.setAttribute("autocorrect", "off");
        filter.setAttribute("autocapitalize", "none");
        filter.setAttribute("writingsuggestions", "false");
        filter.setAttribute("role", "searchbox");
        filter.className = "service-filter";
        filter.setAttribute("aria-placeholder", "Search versions…");
        filter.dataset.empty = "true";
        filter.setAttribute("aria-label", title);
        devOptions.append(filter);
        const versions = [];
        for (const version of values) {
            const choice = document.createElement("button");
            choice.type = "button";
            choice.textContent = version.replace("temurin-", "Temurin ").replace(".0.LTS", " LTS");
            choice.onclick = () => choose(version);
            versions.push(choice);
            devOptions.append(choice);
        }
        const none = document.createElement("div");
        none.setAttribute("role", "status");
        none.textContent = "No matches.";
        none.hidden = true;
        devOptions.append(none);
        filter.oninput = () => {
            const text = filter.innerText.replace(/[\r\n]+/g, " ");
            if (text !== filter.innerText) {
                filter.textContent = text;
                window.getSelection()?.collapse(filter, filter.childNodes.length);
            }
            filter.dataset.empty = String(!text);
            const query = text.trim().toLowerCase();
            for (const choice of versions) choice.hidden = !choice.textContent.toLowerCase().includes(query);
            none.hidden = versions.some(choice => !choice.hidden);
        };
        filter.onkeydown = event => {
            const first = versions.find(choice => !choice.hidden);
            if (event.isComposing) return;
            if (event.key === "ArrowDown" || event.key === "Enter") {
                event.preventDefault();
                if (event.key === "Enter") first?.click();
                else first?.focus();
            }
        };
        const back = document.createElement("button");
        back.type = "button";
        back.textContent = "← All environments";
        back.onclick = () => { environmentChoices(); devOptions.querySelector("button").focus(); };
        devOptions.append(back);
        filter.focus();
    }
    function environmentChoices() {
        devOptions.replaceChildren();
        devPanel.querySelector("strong").textContent = "Development environments";
        for (const [id, [name, os]] of Object.entries(environments)) {
            const item = document.createElement("button");
            item.type = "button";
            item.textContent = name;
            item.onclick = () => create(os, false, null, null, null, null, id);
            devOptions.append(item);
        }
        for (const runtime of JSON.parse(document.documentElement.dataset.runtimeChoices || "[]")) {
            const item = document.createElement("button");
            item.type = "button";
            item.textContent = runtime.name;
            item.onclick = () => pickVersion(runtime.name + " version", runtime.versions, version => {
                const companion = runtime.companions?.[version];
                const open = extra => create(runtime.distro, false, null, null, null, null,
                    runtime.distro === "nixos" ? "nix" : null, {id: runtime.id, name: runtime.name, version, ...extra});
                if (companion) pickVersion(companion.label, companion.versions, v => open({[companion.key]: v}));
                else open({});
            });
            devOptions.append(item);
        }
    }
    devButton.onclick = () => {
        const opening = devPanel.hidden;
        dismiss();
        if (!opening) return;
        environmentChoices();
        devPanel.hidden = false;
        devPanel.style.left = Math.max(4, Math.min(devButton.offsetLeft, strip.clientWidth-devPanel.offsetWidth-4)) + "px";
        devButton.setAttribute("aria-expanded", "true");
        devPanel.querySelector("button").focus();
    };
    function dismiss() {
        devPanel.hidden = true;
        devButton.setAttribute("aria-expanded", "false");
        toolsPanel.hidden = true;
        toolsButton.setAttribute("aria-expanded", "false");
        popup.hidden = true;
        picker.setAttribute("aria-expanded", "false");
    }

    strip.addEventListener("dismiss-os-picker", dismiss);
    strip.querySelector(".sandbox-services").onclick = () => {
        dismiss();
        const doc = guestDocument(active.pane);
        if (active.os !== "debian" || !doc?.documentElement || doc.location.href === "about:blank" ||
            doc.documentElement.dataset.servicesHost === "remote" || doc.location.hash === "#view" && !doc.documentElement.dataset.servicesHost) {
            window.open("?distro=debian&services=1", "_blank", "noopener");
            return;
        }
        doc.documentElement.dataset.openServices = "1";
        doc.dispatchEvent(new Event("try-services"));
    };
    cpu.onclick = () => {
        dismiss();
        guestDocument(active.pane)?.dispatchEvent(new CustomEvent("try-edit-resources", {detail: {titles}}));
    };
    folder.onclick = () => {
        dismiss();
        guestDocument(active.pane)?.dispatchEvent(new Event("try-local-folder"));
    };
    strip.querySelector(".sandbox-repos").onclick = () => {
        dismiss();
        document.dispatchEvent(new Event("try-repositories"));
    };
    document.addEventListener("try-launch-repository", ({detail}) => {
        if (detail.link) {
            const existing = tabs.find(tab => {
                const current = guestDocument(tab.pane)?.location.href;
                const url = current && current !== "about:blank" ? current : tab.pane.src;
                return url && new URL(url).searchParams.get("id") === detail.link;
            });
            if (existing) { existing.button.click(); return; }
        }
        create(detail.distro, false, null, null, detail);
    });
    document.addEventListener("try-launch-service", ({detail}) => {
        const key = ["kw.try.service", detail.parent, detail.name, detail.version].join(":");
        const existing = tabs.find(tab => !tab.shell && tab.pane.dataset.serviceKey === key);
        if (existing) {
            select(existing, false);
            const doc = guestDocument(existing.pane);
            existing.pane.dataset.startPending = detail.action === "stop" || detail.action === "restart" ? detail.action : "1";
            if (doc?.documentElement) {
                doc.documentElement.dataset.openServices = "1";
                doc.dispatchEvent(new Event("try-services"));
                doc.dispatchEvent(new Event("try-service-action"));
            }
            return;
        }
        if (!detail.action || detail.action === "start") create("debian", false, null, null, null, {...detail, key});
    });
    addThemePicker(strip);

    const settings = strip.querySelector(".sandbox-theme-trigger");
    const platform = navigator.userAgentData?.platform || navigator.platform || navigator.userAgent;
    const mac = /Mac|iPhone|iPad|iPod|iOS/i.test(platform);
    const prefix = mac ? "⌘K" : "Ctrl+Shift+Space";
    const help = document.createElement("button");
    help.type = "button";
    help.className = "sandbox-picker sandbox-shortcuts-trigger";
    help.title = "Keyboard shortcuts";
    help.setAttribute("aria-label", help.title);
    help.setAttribute("aria-haspopup", "dialog");
    help.setAttribute("aria-controls", "sandbox-shortcuts");
    help.innerHTML = '<svg aria-hidden="true" width="17" height="17" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><path d="M8 8h8v8H8z M8 8H5a3 3 0 1 1 3-3z M16 8V5a3 3 0 1 1 3 3z M16 16h3a3 3 0 1 1-3 3z M8 16v3a3 3 0 1 1-3-3z"/></svg>';
    const dialog = document.createElement("dialog");
    dialog.id = "sandbox-shortcuts";
    dialog.setAttribute("aria-labelledby", "sandbox-shortcuts-title");
    dialog.innerHTML = `<header><h2 id="sandbox-shortcuts-title">Keyboard shortcuts</h2>
        <button type="button" autofocus aria-label="Close keyboard shortcuts">×</button></header><p><span class="shortcut-prefix" aria-label="${mac ? "Command K" : "Control Shift Space"}"></span> then press an action key.</p>
        <div class="shortcut-columns"><section><h3>Terminal</h3><dl></dl></section>
        <section><h3>Sandbox and connections</h3><dl></dl></section></div>`;
    strip.append(help, dialog);
    const [terminalRows, sandboxRows] = dialog.querySelectorAll("dl");
    function keycap(key) {
        const cap = document.createElement("kbd");
        const paths = {
            Space: "M9 12v4h16v-4",
            Command: "M13 10h8v8h-8z M13 10h-3a3 3 0 1 1 3-3z M21 10V7a3 3 0 1 1 3 3z M21 18h3a3 3 0 1 1-3 3z M13 18v3a3 3 0 1 1-3-3z",
            ArrowLeft: "M23 14H12m5-5-5 5 5 5",
            ArrowRight: "M11 14h11m-5-5 5 5-5 5",
        };
        const legend = ({ Escape: mac ? "esc" : "Esc", Control: "Ctrl" })[key] || key;
        cap.setAttribute("aria-label", key);
        // A square face with a little extra clearance around the Command loops.
        const scale = key === "Command" ? 0.70 : 0.90;
        cap.innerHTML = `<svg aria-hidden="true" viewBox="0 0 36 36" width="36" height="36">
            <rect class="key-edge" x="1" y="2" width="34" height="33" rx="2"/>
            <rect class="key-face" x="1" y="1" width="34" height="32" rx="2"/>
            ${paths[key] ? `<path transform="translate(18 17) scale(${scale}) translate(-17 -14)" d="${paths[key]}" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>`
                : `<text x="18" y="17" dominant-baseline="central" text-anchor="middle" font-size="${legend.length > 3 ? 10 : 13}" fill="currentColor">${legend}</text>`}
        </svg>`;
        cap.title = key;
        return cap;
    }
    dialog.querySelector(".shortcut-prefix").append(...(mac ? ["Command", "K"] : ["Control", "Shift", "Space"]).map(keycap));
    function row(label, key, rows = terminalRows) {
        const name = document.createElement("dt");
        name.textContent = label;
        const binding = document.createElement("dd");
        binding.append(keycap(key));
        rows.append(name, binding);
    }
    help.onclick = () => {
        dismiss();
        if (settings.getAttribute("aria-expanded") === "true") settings.click();
        dialog.showModal();
    };
    dialog.querySelector("button").onclick = () => dialog.close();
    const commands = new Map();
    function bind(key, label, resolve, rows = terminalRows) {
        commands.set(key, resolve);
        row(label, key, rows);
    }
    function bindButton(key, label, control) {
        bind(key, label, () => control);
        control.setAttribute("aria-keyshortcuts", key);
        control.title += " (" + prefix + ", then " + key + ")";
    }
    bindButton("T", "New terminal tab in this sandbox", add);
    for (const [key, label, step] of [
        ["ArrowLeft", "Previous terminal tab", -1], ["ArrowRight", "Next terminal tab", 1],
    ]) {
        bind(key, label, () => tabs.length > 1
            ? tabs[(tabs.indexOf(active) + step + tabs.length) % tabs.length].button : null);
    }
    bindButton("O", "Choose an operating system", picker);
    bindButton("A", "Choose an AI coding tool (Linux)", toolsButton);
    bindButton("S", "Terminal settings", settings);
    bind("M", "Monitor sandbox", () => guestDocument(active.pane)?.querySelector("[data-monitor-shortcut]"));
    bindButton("H", "Show keyboard shortcuts", help);
    row("Close this dialog", "Escape");
    for (const [key, label, id] of [
        ["B", "New branch", "try-new-branch"],
        ["G", "Branch graph", "try-branches"],
        ["L", "Share sandbox", "try-share"],
        ["C", "Image cache", "try-cache"],
        ["Y", "Copy SSH command", "try-copy"],
        ["R", "Copy Rex address", "try-copy-rex"],
        ["D", "Copy Herdr host", "try-copy-herdr"],
        ["F", "Forward port", "try-forward"],
    ]) {
        bind(key, label, () => guestDocument(active.pane)?.getElementById(id), sandboxRows);
    }
    help.setAttribute("aria-keyshortcuts", mac ? "H" : "Control+Shift+Space H");
    help.title = "Keyboard shortcuts (" + prefix + (mac ? ", then H)" : ")");
    let pending;
    function cancelPrefix() {
        clearTimeout(pending);
        pending = undefined;
    }
    function handleShortcut(event) {
        const matches = mac
            ? event.key.toLowerCase() === "k" && event.metaKey && !event.ctrlKey && !event.shiftKey
            : event.code === "Space" && event.ctrlKey && event.shiftKey && !event.metaKey;
        if (!matches && pending === undefined) return;
        if (event.altKey || event.isComposing || event.defaultPrevented || event.getModifierState("AltGraph")) {
            cancelPrefix();
            return;
        }
        const doc = guestDocument(active.pane);
        if ((event.currentTarget !== document && event.currentTarget !== doc) ||
            document.querySelector("dialog[open]") || doc?.querySelector("dialog[open]") ||
            (event.target.closest?.("input,textarea,select,[contenteditable]:not([contenteditable=false])") &&
             !event.target.closest("#try-term,.sandbox-shell"))) {
            cancelPrefix();
            return;
        }
        if (matches) {
            event.preventDefault();
            event.stopImmediatePropagation();
            if (event.repeat) return;
            cancelPrefix();
            if (mac) pending = setTimeout(cancelPrefix, 2500);
            else help.click();
            return;
        }
        cancelPrefix();
        if (event.metaKey || event.ctrlKey || event.shiftKey) return;
        const key = event.key.length === 1 ? event.key.toUpperCase() : event.key;
        const control = commands.get(key)?.();
        if (!control && key !== "Escape") return;
        event.preventDefault();
        event.stopImmediatePropagation();
        if (!event.repeat && control && !control.hidden && !control.disabled) control.click();
    }
    document.addEventListener("keydown", handleShortcut, true);
    window.addEventListener("blur", cancelPrefix);

    strip.addEventListener("keydown", event => {
        if (event.altKey || event.shiftKey || event.ctrlKey || event.metaKey ||
            event.isComposing || event.defaultPrevented || event.getModifierState("AltGraph")) return;
        if (!dialog.open && (!event.target.closest("button") || event.target.closest("[role=dialog]"))) return;
        const key = event.key.length === 1 ? event.key.toUpperCase() : event.key;
        const control = commands.get(key)?.();
        if (!control || control.disabled || control.hidden || (control === help && dialog.open)) return;
        event.preventDefault();
        if (event.repeat) return;
        if (dialog.open) dialog.close();
        control.click();
    });

    const guestDocument = pane => pane === root ? document : pane.contentDocument;
    function updateAdd() {
        const state = guestDocument(active.pane)?.documentElement?.dataset;
        cpu.disabled = !state?.editResources;
        folder.hidden = !state?.localFolder;
        folder.disabled = state?.localFolder !== "ready";
        add.disabled = state?.shellTabs !== "ready";
        const serviceName = active.pane.dataset.serviceName;
        const addLabel = serviceName
            ? "New terminal in " + serviceName + " · " + active.pane.dataset.serviceVersion
            : "New terminal in this sandbox";
        add.title = addLabel;
        add.setAttribute("aria-label", addLabel);
        toolsButton.hidden = !state?.codingTools;
        toolsButton.disabled = add.disabled;
    }
    window.addEventListener("sandbox-shell-availability", () => { if (active) updateAdd(); });

    function select(tab, focus) {
        cancelPrefix();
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

    function create(os, primary = false, ownerPane = null, tool = null, repository = null, service = null, environment = null, runtime = null, resources = null) {
        const number = (counts.get(os) || 0) + 1;
        counts.set(os, number);
        let label = service ? service.name + " · " + service.version : repository?.slug.split("/").at(-1) || tool || (titles[os] || os) + (number > 1 ? " " + number : "");
        if (environment && Object.hasOwn(environments, environment)) label = environments[environment][0];
        if (runtime) label = runtime.name + " · " + runtime.version;
        if (ownerPane?.dataset.serviceName && !tool) {
            const index = (serviceShellCounts.get(ownerPane) || 0) + 1;
            serviceShellCounts.set(ownerPane, index);
            label = ownerPane.dataset.serviceName + " · " + ownerPane.dataset.serviceVersion + " · Shell " + index;
        }
        const pane = ownerPane || (primary ? root : document.createElement("iframe"));
        if (!primary && !ownerPane) {
            const url = new URL(location.pathname, location.origin);
            url.searchParams.set("try", "1");
            url.searchParams.set("distro", os);
            if (resources) for (const [key, value] of Object.entries(resources)) url.searchParams.set(key, String(value));
            if (environment) url.searchParams.set("dev", environment);
            if (runtime) {
                url.searchParams.set("runtime", runtime.id);
                url.searchParams.set("version", runtime.version);
                if (runtime.otp) url.searchParams.set("otp", runtime.otp);
                if (runtime.jdk) url.searchParams.set("jdk", runtime.jdk);
            }
            if (service) {
                // Most services use the single-CPU kernel; Kubernetes needs two cores.
                url.searchParams.set("cpus", String(service.cpus || 1));
                if (service.diskGiB) url.searchParams.set("diskGiB", String(service.diskGiB));
                if (service.memoryMiB) url.searchParams.set("mem", String(service.memoryMiB));
                url.searchParams.set("profile", "services");
                if (service.name === "Prisma Studio") url.searchParams.set("services", "1");
                pane.dataset.serviceKey = service.key;
                pane.dataset.serviceName = service.name;
                pane.dataset.serviceVersion = service.version;
                pane.dataset.startPending = "1";
                try {
                    const link = localStorage.getItem(service.key);
                    if (/^[a-f0-9]{32}$/.test(link || "")) {
                        url.searchParams.set("id", link);
                        url.searchParams.set("layers", localStorage.getItem(service.key + ".layers") || "0");
                        if (localStorage.getItem(service.key + ".studioTools")) url.searchParams.set("studioTools", "1");
                    }
                } catch { /* This tab still works without persistent history. */ }
            }
            if (repository) {
                if (repository.link) {
                    const saved = new URLSearchParams(repository.search);
                    for (const key of ["worker", "cpus", "mem", "diskGiB", "jit", "shared-copy", "baseImage", "layers"]) {
                        if (saved.has(key)) url.searchParams.set(key, saved.get(key));
                    }
                    // Only a selection in this same-origin picker may initialize a missing checkout
                    // on a saved disk. A pasted URL with an id stays resume-only.
                    pane.dataset.repositorySelection = JSON.stringify([repository.link, repository.slug, repository.mode]);
                    url.searchParams.set("id", repository.link);
                    url.hash = "view";
                }
                url.searchParams.set("repo", repository.slug);
                url.searchParams.set("repoMode", repository.mode);
            }
            pane.className = "sandbox-guest-frame";
            pane.title = label + " terminal";
            pane.allow = "cross-origin-isolated; clipboard-write; fullscreen";
            pane.addEventListener("load", () => {
                pane.contentDocument?.addEventListener("keydown", handleShortcut, true);
                if (active?.pane === pane) updateAdd();
            });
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
        button.title = label + " (← / → in tab bar)";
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
            const terminal = tab.shell || guestDocument(pane)?.getElementById("try-term");
            (terminal?.querySelector("textarea, [contenteditable=true], .wterm[tabindex]") || button).focus({preventScroll:true});
        };
        button.onkeydown = event => {
            if (event.altKey || event.shiftKey || event.ctrlKey || event.metaKey || event.isComposing) return;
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

    document.addEventListener("sandbox-reset-terminals", event => {
        const group = tabs.filter(tab => guestDocument(tab.pane) === event.detail);
        const main = group.find(tab => !tab.shell);
        if (!main && group.length) {
            // A user may have closed the original tab while an extra PTY kept its frame alive.
            group[0].shell = null;
            group[0].button.setAttribute("aria-controls", group[0].pane.id);
        }
        if (group.includes(active)) select(main || group[0], false);
        for (const tab of group.filter(tab => tab.shell)) tab.button.parentElement.querySelector(".sandbox-tab-close")?.click();
    });

    const query = new URLSearchParams(location.search);
    create(query.get("distro") || "debian", true, null, null, null, null, query.get("dev"),
        query.has("runtime") ? { name: query.get("runtime"), version: query.get("version") } : null);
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
    document.addEventListener("try-create-sized-sandbox", ({detail}) => {
        create(detail.os, false, null, null, null, null, null, null, detail.resources);
    });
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
                const customize = document.createElement("button");
                customize.type = "button";
                customize.textContent = "Customize resources…";
                customize.onclick = () => {
                    dismiss();
                    document.dispatchEvent(new CustomEvent("try-customize-resources", { detail: {
                        catalog, titles, os: active.os,
                    }}));
                };
                options.append(customize);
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
    devPanel.onkeydown = toolsPanel.onkeydown = popup.onkeydown = event => {
        if (event.defaultPrevented || event.isComposing) return;
        const items = [...event.currentTarget.querySelectorAll("button:not([hidden]):not(:disabled)")];
        const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
        if (items.length && step) {
            event.preventDefault();
            items[(items.indexOf(document.activeElement)+step+items.length)%items.length].focus();
        }
    };
    document.addEventListener("keydown", event => {
        if (event.key === "Escape" && !devPanel.hidden) { dismiss(); devButton.focus(); }
        if (event.key === "Escape" && !toolsPanel.hidden) { dismiss(); toolsButton.focus(); }
        if (event.key === "Escape" && !popup.hidden) { dismiss(); picker.focus(); }
    });
    document.addEventListener("pointerdown", event => { if (!strip.contains(event.target)) dismiss(); });
    window.addEventListener("blur", dismiss);
}
