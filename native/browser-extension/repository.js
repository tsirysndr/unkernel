// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
(() => {
    const host = location.hostname;
    const sourcehut = host === "git.sr.ht";
    const gitlab = host.startsWith("gitlab.") || host === "invent.kde.org" || host === "salsa.debian.org";
    let previous, button, pending;

    function candidate() {
        const path = location.pathname.split("/").filter(Boolean);
        const separator = path.indexOf("-");
        const parts = gitlab
            ? path.slice(0, separator < 0 ? path.length : separator)
            : path.slice(0, 2);
        if (parts.length < 2 || parts.some((s, i) => !(sourcehut && i === 0 ? /^~[a-z0-9_][a-z0-9_.-]{0,98}$/i : /^[a-z0-9_][a-z0-9_.-]{0,99}$/i).test(s))) return;
        if (host === "tangled.org" && !parts[0].includes(".")) return;
        const slug = parts.join("/");
        return sourcehut ? slug : slug.replace(/\.git$/, "");
    }

    async function isPublic(path, signal) {
        const root = location.origin + "/" + path;
        const tangled = host === "tangled.org";
        const response = await fetch(tangled ? root : root + (sourcehut ? "" : ".git") + "/info/refs?service=git-upload-pack", {
            credentials: "omit", cache: "no-store", redirect: "error", referrerPolicy: "no-referrer", signal,
        });
        if (!response.ok) return false;
        if (!tangled) {
            await response.body?.cancel();
            return response.headers.get("content-type")?.split(";")[0] === "application/x-git-upload-pack-advertisement";
        }
        // The public repo page identifies its clone URL even for delegated knots.
        const html = await response.text();
        return html.includes('<meta name="vcs:clone" content="' + root + '"');
    }

    async function hasRootFlake(path, signal) {
        const root = location.origin + "/" + path;
        const opts = { credentials: "omit", referrerPolicy: "no-referrer", redirect: "error",
            signal: AbortSignal.any([signal, AbortSignal.timeout(8000)]) };
        try {
            if (gitlab) {
                const file = await fetch(location.origin + "/api/v4/projects/" + encodeURIComponent(path) +
                    "/repository/files/flake.nix?ref=HEAD", { ...opts, method: "HEAD" });
                return file.ok && file.headers.get("X-Gitlab-File-Path") === "flake.nix";
            }
            if (host === "codeberg.org") {
                const file = await fetch(location.origin + "/api/v1/repos/" + path + "/contents/flake.nix", opts);
                return file.ok && (await file.json()).type === "file";
            }
            // GitHub, Tangled and SourceHut all resolve HEAD on their blob endpoint.
            const file = await fetch(root + "/blob/HEAD/flake.nix", { ...opts, method: "HEAD" });
            return file.ok;
        } catch { return false; }
    }

    function menuIcon(mode) {
        const ns = "http://www.w3.org/2000/svg";
        const svg = document.createElementNS(ns, "svg");
        svg.setAttribute("viewBox", "0 0 24 24");
        svg.setAttribute("aria-hidden", "true");
        svg.setAttribute("focusable", "false");
        const path = document.createElementNS(ns, "path");
        // Git branch and hard drive, drawn on the same 24px grid.
        path.setAttribute("d", mode === "clone"
            ? "M6 8v8m0 0c0-6 12-2 12-8 M8.5 5.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z M8.5 18.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z M20.5 5.5a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0z"
            : "M3 14l3-9h12l3 9 M3 14h18v5H3z M16 16.5h2");
        svg.append(path);
        return svg;
    }

    async function update() {
        const path = candidate();
        if (previous === path) {
            if (button && !button.isConnected) document.body.append(button);
            return;
        }
        previous = path;
        button?.remove();
        button = undefined;
        pending?.abort();
        if (!path) return;
        const controller = new AbortController();
        pending = controller;
        try {
            if (!(await isPublic(path, controller.signal)) || controller.signal.aborted) return;
            const distro = await hasRootFlake(path, controller.signal) ? "nixos" : "debian";
            if (controller.signal.aborted) return;
            const group = document.createElement("div");
            group.className = "unkernel-repo-actions";
            function action(label, mode) {
                const link = document.createElement("a");
                const url = new URL("https://ssh.tsiry-sandratraina.com/try/");
                url.searchParams.set("distro", distro);
                url.searchParams.set("repo", host + "/" + path);
                url.searchParams.set("repoMode", mode);
                link.href = url.href;
                link.target = "_blank";
                link.rel = "noopener noreferrer";
                link.textContent = label;
                link.title = mode === "clone" ? "Git clone on the " + (distro === "nixos" ? "NixOS" : "Debian") + " sandbox disk" : "Mount with ArtifactFS";
                return link;
            }
            const toggle = document.createElement("button");
            toggle.type = "button";
            toggle.textContent = "⋮";
            toggle.title = "Repository options";
            toggle.setAttribute("aria-label", toggle.title);
            const menu = document.createElement("div");
            menu.popover = "auto";
            menu.className = "unkernel-repo-menu";
            for (const [label, mode] of [["Clone a local copy", "clone"], ["Mount files on demand", "mount"]]) {
                const item = action(label, mode);
                item.prepend(menuIcon(mode));
                menu.append(item);
            }
            menu.addEventListener("click", () => menu.hidePopover());
            toggle.popoverTargetElement = menu;
            group.append(action("Open in Sandbox", "clone"), toggle, menu);
            button = group;
            document.body.append(group);
        } catch { /* Private repositories and failed anonymous checks have no action. */ }
    }
    void update();
    // Turbo and other client routers can replace the body on same-document visits.
    new MutationObserver(update).observe(document.documentElement, { childList: true, subtree: true });
    window.addEventListener("popstate", update);
    window.navigation?.addEventListener("currententrychange", update);
    window.addEventListener("pageshow", () => { previous = undefined; void update(); });
})();
