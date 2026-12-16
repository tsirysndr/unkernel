// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { Command } from "./ForwardPort.tsx";
import { networkCommand } from "../gateway/session.ts";

export function Network({ close, ip }: { close: () => void; ip: string }) {
    const dialog = useRef<HTMLDialogElement>(null);
    const [command, setCommand] = useState("");
    const [busy, setBusy] = useState(false);
    const [message, setMessage] = useState("");
    useLayoutEffect(() => {
        dialog.current?.showModal();
    }, []);
    useEffect(() => {
        if (!command) return;
        const timer = setTimeout(() => {
            setCommand("");
            setMessage("The invitation expired. Generate a new command to connect.");
        }, 295_000);
        return () => clearTimeout(timer);
    }, [command]);
    async function generate() {
        setBusy(true);
        setMessage("");
        try {
            setCommand(await networkCommand());
        } catch (error) {
            setMessage(error instanceof Error ? error.message : "Could not generate command.");
        } finally {
            setBusy(false);
        }
    }
    return (
        <dialog className="branch-dialog forward-dialog" ref={dialog} onClose={close} aria-labelledby="network-title">
            <header>
                <h2 id="network-title">Private network</h2>
                <button aria-label="Close" onClick={close}>
                    ×
                </button>
            </header>
            <div className="forward-content whitespace-normal px-[18px] py-4 text-[14px]">
                <p>
                    Connect your computer to this browser’s sandbox network. This command starts a separate Tailscale
                    client with a local SOCKS5 proxy. Your current VPN stays connected.
                </p>
                <p>
                    Run it in a Linux or macOS terminal with the standalone tailscale and tailscaled binaries installed.
                    On macOS, use <code>brew install tailscale</code>.
                </p>
                {command ? (
                    <Command command={command} label="Join network" />
                ) : (
                    <button className="px-4! py-2!" disabled={busy} onClick={generate}>
                        {busy ? "Generating…" : "Generate join command"}
                    </button>
                )}
                <p role="status">{message || "The invitation is private, works once, and expires in five minutes."}</p>
                <p>
                    The network shell loads your Bash, Zsh, or Fish configuration. Run <code>ping -c 3 {ip}</code> to reach this sandbox. Use{" "}
                    <code>exit</code> to disconnect.
                </p>
            </div>
        </dialog>
    );
}
