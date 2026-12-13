// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useLayoutEffect, useRef } from "react";
import { WTerm } from "@wterm/dom";
import { ctrlCInterrupts, setTermFont, TERM_OPTIONS } from "./term.ts";

type Chunk = string | Uint8Array;
const channelName = (link: string) => "kw.try.console." + link;
const historyLimit = 256 * 1024;

/** A second tab shares the running shell without mounting its disk twice. */
export function publishConsole(input: (data: Chunk) => void) {
	let channel: BroadcastChannel | undefined;
	let history: Chunk[] = [], bytes = 0;
	const views = new Set<string>();
	function close() {
		channel?.postMessage({ type: "closed" });
		channel?.close();
		channel = undefined;
		views.clear();
	}
	addEventListener("pagehide", close);
	return {
		register(link: string) {
			if (channel || !link) return;
			if (typeof BroadcastChannel === "undefined") return;
			channel = new BroadcastChannel(channelName(link));
			channel.onmessage = ({ data }) => {
				if (data.type === "attach") {
					views.add(data.view);
					channel?.postMessage({ type: "history", view: data.view, history, title: document.title });
				} else if (data.type === "detach") views.delete(data.view);
				else if (data.type === "input" && views.has(data.view) && (typeof data.text === "string" || data.text instanceof Uint8Array)) input(data.text);
			};
		},
		write(chunk: Chunk) {
			history.push(chunk);
			bytes += chunk.length;
			while (bytes > historyLimit && history.length > 1) bytes -= history.shift()!.length;
			if (views.size) channel?.postMessage({ type: "output", chunk });
		},
		close() { close(); removeEventListener("pagehide", close); history = []; },
	};
}

export function BranchView({ link, name, boot }: { link: string; name: string; boot: () => void }) {
	const ref = useRef<HTMLDivElement>(null);
	useLayoutEffect(() => {
		const el = ref.current!;
		const channel = new BroadcastChannel(channelName(link));
		const view = crypto.randomUUID();
		let attached = false, disposed = false;
		const input = (text: Chunk) => channel.postMessage({ type: "input", view, text });
		setTermFont(el, 16);
		const term = new WTerm(el, { ...TERM_OPTIONS, onData: input, onBinary: input });
		ctrlCInterrupts(el, term);
		let timer: ReturnType<typeof setTimeout>;
		const detach = () => channel.postMessage({ type: "detach", view });
		addEventListener("pagehide", detach);
		void term.init().then(() => {
			if (disposed) return;
			channel.onmessage = ({ data }) => {
				if (data.type === "history" && data.view === view && !attached) {
					attached = true;
					if (data.title) document.title = data.title;
					clearTimeout(timer);
					for (const chunk of data.history) term.write(chunk);
					term.focus();
				} else if (data.type === "output" && attached) term.write(data.chunk);
				else if (data.type === "closed" && attached) boot();
			};
			channel.postMessage({ type: "attach", view });
			timer = setTimeout(boot, 1200);
		});
		return () => {
			disposed = true;
			clearTimeout(timer);
			removeEventListener("pagehide", detach);
			detach(); channel.close(); term.destroy();
		};
	}, [link, boot]);
	return <main id="try"><div id="try-bar">{name}</div><div id="try-terminal-pane"><div id="try-term" ref={ref}/></div></main>;
}
