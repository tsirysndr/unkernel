// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The page: a slim bar on top (#try-bar: the image's name, the ssh command
// with Copy, Rex, Herdr and Link buttons, the tunnel's state as a coloured
// dot, the tailnet host name and address once joined, a JIT badge, and that
// closing the tab ends the sandbox) and one wterm terminal filling the rest
// (#try-term; the terminal wiring of the desktop's terminals, term.ts).
// While the kernel boots the terminal shows the host's lines and the
// kernel's console (boot.ts, through index.ts onTryBootOutput()); once the
// guest is set up (tryGuestReady(): user space runs, the sandbox prompt is
// in place) it runs the default user's login shell on a pty below the boot
// log (vm.spawn(), as the gateway's /terminals), spawned again whenever it
// exits, until the kernel stops.
import { ImageCache } from "./ImageCache.tsx";
import type { CacheImage } from "../../../js/web/image-cache.ts";
import { WTerm } from "@wterm/dom";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { KernelHandle, Pty } from "../../../js/core/index.ts";
import type { TryConfig } from "./config.ts";
import { copy, onTryBootOutput, termSize, try$, tryGuestReady, useTry, type TryPhase } from "./index.ts";
import { ctrlCInterrupts, setTermFont, TERM_OPTIONS, termPixels } from "./term.ts";

const DIM = "\x1b[90m", RED = "\x1b[31m", OFF = "\x1b[0m";
const FONT_PX = 16;
/** The output pump yields a task every so often, so typing stays responsive (web/src/wterms.ts). */
const SLICE_MS = 16, SLICE_BYTES = 262144;
const SPAWN_TIMEOUT_MS = 120_000;
const delay = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
/** A task boundary that background tabs do not throttle. */
const yieldTask = () => new Promise<void>((resolve) => {
	const ch = new MessageChannel();
	ch.port1.onmessage = () => { ch.port1.close(); resolve(); };
	ch.port2.postMessage(0);
});

function revealPrompt(el: HTMLElement): void {
	el.scrollTop = el.scrollHeight;
	el.querySelector("textarea")?.focus({ preventScroll: true });
}

/** The terminal: the boot's console, then the shell, spawned again when it exits. */
function runTerminal(el: HTMLElement, cfg: TryConfig, setShellReady: (ready: boolean) => void): () => void {
	setTermFont(el, FONT_PX);
	let shell: Pty | null = null, gone = false, booting = true;
	/** The kernel, once boot.ts made it (its console takes what is typed while booting). */
	const kernel = () => try$.get().vm ?? undefined;
	const term = new WTerm(el, {
		...TERM_OPTIONS,
		onData: (d) => { if (shell) void shell.write(d).catch(() => {}); else if (booting) kernel()?.write(d); },
		onBinary: (d) => { if (shell) void shell.write(d).catch(() => {}); },
		onResize: (cols, rows) => {
			termSize.cols = cols;
			termSize.rows = rows;
			const px = termPixels(el, term);
			if (shell) shell.resize(cols, rows, px.x, px.y); else kernel()?.resize(cols, rows);
		},
	});
	ctrlCInterrupts(el, term);
	let early: (string | Uint8Array)[] | null = [];
	const write = (d: string | Uint8Array) => { if (early) early.push(d); else if (!gone) term.write(d); };
	void term.init().then(() => {
		const q = early ?? [];
		early = null;
		for (const d of q) term.write(d);
		el.querySelector("textarea")?.setAttribute("enterkeyhint", "enter");
		termSize.cols = term.cols;
		termSize.rows = term.rows;
		if (!cfg.coarse) term.focus();
	});

	// The host's lines and the kernel's console while it boots, then the shell.
	const offOutput = onTryBootOutput(write);
	let seen: KernelHandle | null = null;
	const onVm = () => {
		const vm = try$.get().vm;
		if (!vm || vm === seen) return;
		seen = vm;
		void tryGuestReady(vm).then(() => { if (!gone && seen === vm) void shells(vm); });
	};
	const offTry = try$.subscribe(onVm);
	onVm();

	async function pump(s: Pty) {
		const reader = s.output.getReader();
		let since = performance.now(), bytes = 0;
		let first = true;
		try {
			for (;;) {
				const r = await reader.read();
				if (r.done) return;
				if (gone) { void reader.cancel(); return; }
				write(r.value);
				if (first) {
					first = false;
					setShellReady(true);
					requestAnimationFrame(() => {
						if (shell !== s || gone) return;
						el.scrollTop = el.scrollHeight;
						if (!cfg.coarse) revealPrompt(el);
					});
				}
				bytes += r.value.length;
				if (bytes >= SLICE_BYTES || performance.now() - since >= SLICE_MS) {
					await yieldTask();
					since = performance.now();
					bytes = 0;
				}
			}
		} catch { /* the session failed: `ended` says why */ }
	}

	async function shells(vm: KernelHandle) {
		booting = false;
		offOutput();
		let exited = false;
		void vm.exited.then(() => { exited = true; });
		write(`\r\n${DIM}[host] Opening the login shell…${OFF}\r\n`);
		term.fit();
		while (!gone && !exited) {
			try {
				const px = termPixels(el, term);
				shell = await vm.spawn(undefined, [], { env: { _kw_neofetch: "1" }, cols: term.cols, rows: term.rows, xpixel: px.x, ypixel: px.y, timeout: SPAWN_TIMEOUT_MS });
			} catch (e) {
				if (gone || exited) break;
				write(`\r\n${RED}[host] the shell could not start: ${(e as Error)?.message ?? e}${OFF}\r\n`);
				await delay(3000);
				continue;
			}
			if (gone) { void shell.close().catch(() => {}); break; }
			el.scrollTop = el.scrollHeight;
			if (!cfg.coarse) term.focus();
			await pump(shell);
			await shell.ended.catch(() => {});
			shell = null;
			if (!gone) setShellReady(false);
			if (gone || exited) break;
			write(`\r\n${DIM}[host] the shell exited; starting a new one${OFF}\r\n`);
			await delay(400);
		}
		if (exited && !gone) write(`\r\n${RED}[host] the machine stopped. Reload the page for a new sandbox.${OFF}\r\n`);
	}

	return () => {
		gone = true;
		offTry();
		offOutput();
		void shell?.close().catch(() => {});
	};
}

const DOT: Record<TryPhase, string> = { off: "#555", registering: "#f5a524", connecting: "#f5a524", online: "#45d483", offline: "#ff6166", failed: "#ff6166", expired: "#ff6166" };
const WORD: Record<TryPhase, string> = { off: "off", registering: "registering", connecting: "connecting", online: "online", offline: "offline", failed: "failed", expired: "expired" };

export function TryBar({ bsd, diskImage, herdrReady = true, cfg, showPrompt }: { bsd?: string; diskImage?: CacheImage; herdrReady?: boolean; cfg: TryConfig; showPrompt?: () => void }) {
	const distro = cfg.distro;
	const cacheImage = bsd ? diskImage : distro?.segmented ? { url: new URL(distro.url, location.href).href, size: distro.size } : undefined;
	const v = useTry((s) => s);
	// Which button copied last, and what it says for 1.5 s.
	const [copied, setCopied] = useState<{ id: string; word: "Copied" | "Copy failed" } | null>(null);
	useEffect(() => {
		if (!copied) return;
		const t = setTimeout(() => setCopied(null), 1500);
		return () => clearTimeout(t);
	}, [copied]);
	// "name@host" of the ssh command; Rex connects to ssh://name@host, Herdr to name@host.
	const target = v.ssh.replace(/^ssh\s+/, "");
	const copyButton = (id: string, label: string, text: string, title: string) => (
		<button id={id} type="button" title={title} aria-label={label} onMouseDown={(e) => e.preventDefault()}
			onClick={() => { void copy(text).then((ok) => setCopied({ id, word: ok ? "Copied" : "Copy failed" })); }}>
			{copied?.id === id ? copied.word : label}
		</button>
	);
	const tailnet = v.tailnet.state === "running" ? `${v.tailnet.hostname}${v.tailnet.ip ? ` ${v.tailnet.ip}` : ""}` : v.tailnet.state === "failed" ? "tailnet: not joined" : "";
	return (
		<div id="try-bar">
			<span className="group" title={`tunnel ${WORD[v.phase]}${v.error ? `: ${v.error}` : ""}`}>
				<span aria-hidden="true" className="dot" style={{ background: DOT[v.phase] }} />
				<span className="dim">{WORD[v.phase]}</span>
			</span>
			{v.ssh ? (
				<span className="group">
					<span id="try-distro" className="dim" title="the image this sandbox boots (?distro=; it is part of the link)">{bsd ?? cfg.distro.name}</span>
					<code id="try-ssh">{v.ssh}</code>
					{v.phase === "expired" ? (
						<button type="button" title={`${v.error ?? "The sandbox is gone"}. Reload the page to get a new name.`} onClick={() => location.reload()}>Reload</button>
					) : <>
						{copyButton("try-copy", "Copy SSH", v.ssh, `Copy the ssh command: ${v.ssh}`)}
						{bsd === "netbsd" || bsd === "openbsd" ? <button type="button" disabled title="Rex Server is unavailable for this OS">Copy Rex</button> : copyButton("try-copy-rex", "Copy Rex", `ssh://${target}`, `Copy the Rex server address ssh://${target} (Rex: Connect to server, or rex -S ssh://${target})`)}
						{!herdrReady ? <button type="button" disabled title="Waiting for the guest login service">Copy Herdr</button> : copyButton("try-copy-herdr", "Copy Herdr", target, `Copy the Herdr host ${target} (Herdr: Add host over SSH)`)}
						{!bsd && v.link && copyButton("try-copy-link", "Link", location.href, "Copy this sandbox's link: open it later in this browser to get the same ssh name and your files back")}
					</>}
				</span>
			) : v.stillOpen ? (
				<span className="group">
					<span className="err truncate" title={v.error}>{v.error ?? "that sandbox is still open"}</span>
					<button id="try-reload" type="button" title="Close the other tab of this sandbox, then reload" onClick={() => location.reload()}>Reload</button>
				</span>
			) : <span className="dim truncate">{v.phase === "failed" ? v.error ?? "Registration failed" : v.restoring ? "reopening the sandbox…" : "registering with the gateway…"}</span>}
			{cacheImage && <ImageCache image={cacheImage} distro={bsd ?? distro?.name ?? "Sandbox"} />}
			{tailnet && <span id="try-tailnet" className="dim truncate sm" title="the sandbox tailnet">{tailnet}</span>}
			{cfg.jit && <span id="try-jit" className="badge" title="kwemu's JIT tier is on">JIT</span>}
			{showPrompt && <button type="button" className="right" title="Scroll the terminal to the shell prompt" onClick={showPrompt}>Shell prompt</button>}
			<span className={`dim wide${showPrompt ? "" : " right"}`}>closing this tab ends the sandbox</span>
		</div>
	);
}

export function TryApp({ cfg }: { cfg: TryConfig }) {
	const ref = useRef<HTMLDivElement>(null);
	const [shellReady, setShellReady] = useState(false);
	useLayoutEffect(() => runTerminal(ref.current!, cfg, setShellReady), [cfg]);
	return (
		<div id="try">
			<TryBar cfg={cfg} showPrompt={shellReady ? () => revealPrompt(ref.current!) : undefined} />
			<div id="try-terminal-pane">
				<div id="try-term" ref={ref} />
			</div>
		</div>
	);
}
