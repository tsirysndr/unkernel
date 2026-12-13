// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Entry: read the URL (config.ts), render the page (TryApp.tsx), register
// with the gateway and open the tunnel (index.ts startTry()) while the
// browser is checked (the SDK's checkSupport(): JSPI) and the kernel boots
// (boot.ts). A browser without JSPI gets the reason in the terminal.
import "@wterm/dom/src/terminal.css";
import "./style.css";
import { flushSync } from "react-dom";
import { createRoot } from "react-dom/client";
import { checkSupport } from "../../../js/core/index.ts";
import { boot, host } from "./boot.ts";
import { BranchView } from "./branch-view.tsx";
import { LINK_RE } from "./registration.ts";
import { readConfig } from "./config.ts";
import { startTry } from "./index.ts";
import { TryApp } from "./TryApp.tsx";

const cfg = readConfig();
const requested = new URLSearchParams(location.search).get("distro");
const bsdName = requested === "freebsd" || requested === "openbsd" || requested === "netbsd" ? requested : null;
const bsd = bsdName ? await import("./BsdTryApp.tsx") : undefined;
const unavailable = bsdName ? null : cfg.distroWhy;
// Rendered at once, so the terminal exists before the first host line.
const root = createRoot(document.getElementById("root")!);
function openSandbox() {
	flushSync(() => root.render(unavailable
		? <main id="try"><div id="try-bar" role="status">{unavailable}</div></main>
		: bsd && bsdName ? <bsd.BsdTryApp name={bsdName} cfg={cfg} /> : <TryApp cfg={cfg} />));

	if (!bsdName && !unavailable) void (async () => {
		startTry(cfg);
		const s = await checkSupport();
		if (!s.wasm || !s.bigint || !s.jspi) {
			host(`this browser cannot run the sandbox: ${s.problems.join("; ") || "no WebAssembly with JSPI"}. Use a current Chrome, Edge or Firefox.`, "err");
			return;
		}
		try {
			await boot(cfg);
		} catch (e) {
			host(`the boot failed: ${(e as Error)?.message ?? e}`, "err");
			console.error(e);
		}
	})();
}
const params = new URLSearchParams(location.search);
const link = params.get("id");
if (location.hash === "#view" && link && LINK_RE.test(link) && typeof BroadcastChannel !== "undefined") {
	root.render(<BranchView link={link} name={params.get("distro") ?? "Sandbox"} boot={openSandbox}/>);
} else openSandbox();
