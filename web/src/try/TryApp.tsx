// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Try mode's page (main.tsx renders it instead of the desktop when
// config.try): one wterm terminal filling the viewport (#try-term, the
// desktop's terminal wiring from wterms.ts: font, Ctrl-C, size to the
// box, colours from style.css's `#try .wterm`) and a slim bar above it
// (#try-bar: the ssh command with Copy, the tunnel's state as a coloured
// dot, the tailnet host name and address once joined, a JIT badge, and
// that closing the tab ends the sandbox). While the kernel boots the
// terminal shows the host's steps (the store's label) and the kernel's
// console (boot.ts's output callback); once the guest is set up
// (tryGuestReady(): user space runs, the sandbox prompt is in place) it
// runs the default user's login shell on a pty below the boot log (vm.spawn(), as
// the gateway's /terminals), spawned again whenever it exits, until the
// kernel stops. boot.ts still needs its console element (#term): it is
// here too, off screen. ui.ask() questions (the data disk open in another
// tab) get the desktop's dialog (Confirm); nothing else of the desktop.
import "@wterm/dom/src/terminal.css";
import { ImageCache } from "./ImageCache.tsx";
import type { CacheImage } from "../../../js/web/image-cache.ts";
import { WTerm } from "@wterm/dom";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Confirm } from "../components/Overlays.tsx";
import { KW } from "../kw.ts";
import type { KernelHandle, Pty } from "../sdk.ts";
import { ui$ } from "../store.ts";
import { ctrlCInterrupts, setTermFont, TERM_OPTIONS } from "../wterms.ts";
import { copy, onTryBootOutput, try$, tryGuestReady, useTry, type TryPhase } from "./index.ts";

const DIM = "\x1b[90m", RED = "\x1b[31m", OFF = "\x1b[0m";
/** The output pump yields a task every so often, so typing stays responsive (wterms.ts). */
const SLICE_MS = 16, SLICE_BYTES = 262144;
const SPAWN_TIMEOUT_MS = 120_000;
const delay = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
/** A task boundary that background tabs do not throttle. */
const yieldTask = () => new Promise<void>((resolve) => {
	const ch = new MessageChannel();
	ch.port1.onmessage = () => { ch.port1.close(); resolve(); };
	ch.port2.postMessage(0);
});

/** The terminal: the boot's console, then the shell, spawned again when it exits. */
function revealPrompt(el: HTMLElement): void {
	el.scrollTop = el.scrollHeight;
	el.querySelector("textarea")?.focus({ preventScroll: true });
}

function runTerminal(el: HTMLElement, setShellReady: (ready: boolean) => void): () => void {
	setTermFont(el, Math.max(16, KW.config.fontSize));
	let shell: Pty | null = null, gone = false, booting = true;
	const pixels = () => {
		const cell = parseFloat(el.style.getPropertyValue("--term-cell-width")) || 0, row = parseFloat(el.style.getPropertyValue("--term-row-height")) || 0;
		return { x: Math.min(0xffff, Math.round(term.cols * cell)), y: Math.min(0xffff, Math.round(term.rows * row)) };
	};
	/** The kernel, once boot.ts made it (its console takes what is typed while booting, as the desktop's terminal 0). */
	const kernel = () => KW.vm as KernelHandle | undefined;
	const term = new WTerm(el, {
		...TERM_OPTIONS,
		onData: (d) => { const s = KW.ui ? KW.ui.applyCtrl(d) : d; if (shell) void shell.write(s).catch(() => {}); else if (booting) kernel()?.write(s); },
		onBinary: (d) => { if (shell) void shell.write(d).catch(() => {}); },
		onResize: (cols, rows) => { const px = pixels(); if (shell) shell.resize(cols, rows, px.x, px.y); else kernel()?.resize(cols, rows); },
	});
	ctrlCInterrupts(el, term);
	let early: (string | Uint8Array)[] | null = [];
	const write = (d: string | Uint8Array) => { if (early) early.push(d); else if (!gone) term.write(d); };
	void term.init().then(() => {
		const q = early ?? [];
		early = null;
		for (const d of q) term.write(d);
		el.querySelector("textarea")?.setAttribute("enterkeyhint", "enter");
		if (!KW.config.coarse) term.focus();
	});

	// The host's steps, as the boot indicator would show them.
	let label = "";
	const onUi = () => {
		const s = ui$().get();
		if (!booting || s.label === label) return;
		label = s.label;
		if (s.state === "loading" || s.state === "booting") write(`${DIM}[host] ${label}…${OFF}\r\n`);
		if (s.state === "error") write(`\r\n${RED}[host] ${s.fatal ? `${s.fatal.title}: ${s.fatal.msg}` : "the boot failed"}${OFF}\r\n`);
	};
	const offUi = ui$().subscribe(onUi);
	onUi();

	// The kernel's console while it boots, then the shell.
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
						if (!KW.config.coarse) revealPrompt(el);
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
				const px = pixels();
				shell = await vm.spawn(undefined, [], { env: { _kw_neofetch: "1" }, cols: term.cols, rows: term.rows, xpixel: px.x, ypixel: px.y, timeout: SPAWN_TIMEOUT_MS });
			} catch (e) {
				if (gone || exited) break;
				write(`\r\n${RED}[host] the shell could not start: ${(e as Error)?.message ?? e}${OFF}\r\n`);
				await delay(3000);
				continue;
			}
			if (gone) { void shell.close().catch(() => {}); break; }
			el.scrollTop = el.scrollHeight;
			if (!KW.config.coarse) term.focus();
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
		offUi();
		offTry();
		offOutput();
		void shell?.close().catch(() => {});
	};
}

const DOT: Record<TryPhase, string> = { off: "#555", registering: "#f5a524", connecting: "#f5a524", online: "#45d483", offline: "#ff6166", failed: "#ff6166", expired: "#ff6166" };
const WORD: Record<TryPhase, string> = { off: "off", registering: "registering", connecting: "connecting", online: "online", offline: "offline", failed: "failed", expired: "expired" };

export function TryBar({ bsd, diskImage, herdrReady = true, showPrompt }: { bsd?: string; diskImage?: CacheImage; herdrReady?: boolean; showPrompt?: () => void }) {
	const distro = KW.config.distro;
	const cacheImage = bsd ? diskImage : distro?.segmented ? { url: new URL(distro.url, location.href).href, size: distro.size } : undefined;
	const v = useTry((s) => s);
	const [copied, setCopied] = useState<{ id: string; label: string } | null>(null);
	useEffect(() => {
		if (!copied) return;
		const t = setTimeout(() => setCopied(null), 1500);
		return () => clearTimeout(t);
	}, [copied]);
	const target = v.ssh.replace(/^ssh\s+/, "");
	const copyButton = (id: string, label: string, text: string, title: string) => (
		<button id={id} type="button" title={title} aria-label={title}
			className="flex-none rounded border border-white/15 px-1.5 leading-5 text-[#c9d1d9] hover:bg-white/10"
			onMouseDown={(e) => e.preventDefault()}
			onClick={() => { void copy(text).then((ok) => setCopied({ id, label: ok ? "Copied" : "Copy failed" })); }}>
			{copied?.id === id ? copied.label : label}
		</button>
	);
	const tailnet = v.tailnet.state === "running" ? `${v.tailnet.hostname}${v.tailnet.ip ? ` ${v.tailnet.ip}` : ""}` : v.tailnet.state === "failed" ? "tailnet: not joined" : "";
	return (
		<div id="try-bar" className="flex items-center gap-3 overflow-hidden border-b border-white/10 bg-[#0b0d12] px-3 font-mono text-[12px] leading-7 text-[#c9d1d9] select-none">
			<span className="flex min-w-0 items-center gap-1.5" title={`tunnel ${WORD[v.phase]}${v.error ? `: ${v.error}` : ""}`}>
				<span aria-hidden="true" className="inline-block size-2 flex-none rounded-full" style={{ background: DOT[v.phase] }} />
				<span className="flex-none text-[#8b949e]">{WORD[v.phase]}</span>
			</span>
			{v.ssh ? (
				<span className="flex min-w-0 items-center gap-1.5">
					<code id="try-ssh" className="min-w-0 truncate text-[#e6edf3] select-all">{v.ssh}</code>
					{v.phase === "expired" ? (
						<button type="button" className="flex-none rounded border border-white/15 px-1.5 leading-5 text-[#c9d1d9] hover:bg-white/10"
							title={v.error} onClick={() => location.reload()}>Reload</button>
					) : <>
						{copyButton("try-copy", "Copy SSH", v.ssh, "Copy the SSH command")}
						{bsd === "netbsd" || bsd === "openbsd" ? <button type="button" disabled title="Rex Server is unavailable for this OS">Copy Rex</button> : copyButton("try-copy-rex", "Copy Rex", `ssh://${target}`, "Copy the Rex SSH address")}
						{!herdrReady ? <button type="button" disabled title="Waiting for the guest login service">Copy Herdr</button> : copyButton("try-copy-herdr", "Copy Herdr", target, "Copy the Herdr SSH host")}
					</>}
				</span>
			) : <span className="truncate text-[#8b949e]">{v.phase === "failed" ? v.error ?? "Registration failed" : "registering with the gateway…"}</span>}
			{cacheImage && <ImageCache image={cacheImage} distro={bsd ?? distro?.name ?? "Sandbox"} />}
			{tailnet && <span id="try-tailnet" className="hidden truncate text-[#8b949e] sm:inline" title="the sandbox tailnet">{tailnet}</span>}
			{KW.config.jit && <span id="try-jit" className="flex-none rounded border border-white/15 px-1 text-[9px] leading-4 tracking-wide text-[#8b949e]" title="kwemu's JIT tier is on">JIT</span>}
			{showPrompt && <button type="button" className="ml-auto flex-none rounded border border-white/15 px-1.5 leading-5 hover:bg-white/10" onClick={showPrompt}>Shell prompt</button>}
			<span className="hidden flex-none text-[#8b949e] lg:inline">closing this tab ends the sandbox</span>
		</div>
	);
}

export function TryApp() {
	const ref = useRef<HTMLDivElement>(null);
	const [shellReady, setShellReady] = useState(false);
	useLayoutEffect(() => runTerminal(ref.current!, setShellReady), []);
	return (
		<div id="try">
			<TryBar showPrompt={shellReady ? () => revealPrompt(ref.current!) : undefined} />
			<div id="try-terminal-pane">
				<div id="try-term" ref={ref} />
			</div>
			{/* boot.ts's console (its terminal 0), off screen: this page shows the kernel's output in #try-term instead. */}
			<div id="term" aria-hidden="true" className="pointer-events-none invisible fixed top-0 left-[-300vw] h-[600px] w-[960px]" />
			<Confirm />
		</div>
	);
}
