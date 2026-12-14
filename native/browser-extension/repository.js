// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
(() => {
    const host = location.hostname;
    let previous, button, pending;

    function candidate() {
        const path = location.pathname.split("/").filter(Boolean);
        const separator = path.indexOf("-");
        const parts = host === "gitlab.com"
            ? path.slice(0, separator < 0 ? path.length : separator)
            : path.slice(0, 2);
        if (parts.length < 2 || parts.some(s => !/^[a-z0-9_][a-z0-9_.-]*$/i.test(s))) return;
        if (host === "tangled.org" && !parts[0].includes(".")) return;
        return parts.join("/").replace(/\.git$/, "");
    }

    async function isPublic(path, signal) {
        const root = location.origin + "/" + path;
        const tangled = host === "tangled.org";
        const response = await fetch(tangled ? root : root + ".git/info/refs?service=git-upload-pack", {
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
            const link = document.createElement("a");
            const url = new URL("https://ssh.tsiry-sandratraina.com/try/");
            url.searchParams.set("distro", "debian");
            url.searchParams.set("repo", host + "/" + path);
            link.href = url.href;
            link.target = "_blank";
            link.rel = "noopener noreferrer";
            link.textContent = "Open in Unkernel";
            link.title = "Mount this public repository in a Debian sandbox";
            link.style.cssText = "position:fixed;bottom:20px;right:20px;z-index:2147483647;background:#101416;color:#ebf6f4;border:1px solid #00ffd7;padding:9px 14px;font:600 13px/1.4 system-ui;text-decoration:none";
            button = link;
            document.body.append(link);
        } catch { /* Private repositories and failed anonymous checks have no action. */ }
    }
    void update();
    // Turbo and other client routers can replace the body on same-document visits.
    new MutationObserver(update).observe(document.documentElement, { childList: true, subtree: true });
    window.addEventListener("popstate", update);
    window.navigation?.addEventListener("currententrychange", update);
    window.addEventListener("pageshow", () => { previous = undefined; void update(); });
})();
