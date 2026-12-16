// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useLayoutEffect, useRef, useState } from "react";
import { copy } from "../gateway/session.ts";

function validPort(value: string) {
    return /^\d{1,5}$/.test(value) && Number(value) >= 1 && Number(value) <= 65535;
}

export function Command({ label, command }: { label: string; command: string }) {
    const [result, setResult] = useState("");

    return (
        <section className="forward-command mt-3 grid grid-cols-[1fr_auto] items-center gap-x-3 gap-y-2">
            <strong>{label}</strong>
            <button
                type="button"
                aria-label={"Copy " + label + " command"}
                onClick={async () => setResult((await copy(command)) ? "Copied" : "Copy failed")}
            >
                {result || "Copy"}
            </button>
            <code>{command}</code>
        </section>
    );
}

export function ForwardPort({ target, rex, close }: { target: string; rex: boolean; close: () => void }) {
    const dialog = useRef<HTMLDialogElement>(null);

    const [local, setLocal] = useState("8000");

    const [guest, setGuest] = useState("8000");

    useLayoutEffect(() => {
        dialog.current?.showModal();
    }, []);

    const valid = validPort(local) && validPort(guest);
    const mapping = `127.0.0.1:${Number(local)}:127.0.0.1:${Number(guest)}`;
    return (
        <dialog className="branch-dialog forward-dialog" aria-labelledby="forward-title" ref={dialog} onClose={close}>
            <header>
                <h2 id="forward-title">Forward port</h2>
                <button type="button" aria-label="Close" onClick={() => dialog.current?.close()}>
                    ×
                </button>
            </header>
            <div className="forward-content whitespace-normal px-[18px] py-4 text-[14px]">
                <p>
                    Run a command on your computer. Keep this sandbox tab and the tunnel open while using the service.
                </p>
                <div className="forward-ports mb-4 grid grid-cols-2 gap-x-3 gap-y-2">
                    <label className="grid gap-[5px]">
                        Local port
                        <input
                            autoFocus
                            type="number"
                            min="1"
                            max="65535"
                            step="1"
                            placeholder="8000"
                            value={local}
                            onChange={(e) => setLocal(e.target.value)}
                        />
                    </label>
                    <label className="grid gap-[5px]">
                        Sandbox port
                        <input
                            type="number"
                            min="1"
                            max="65535"
                            step="1"
                            placeholder="8000"
                            value={guest}
                            onChange={(e) => setGuest(e.target.value)}
                        />
                    </label>
                </div>
                {valid ? (
                    <>
                        <Command
                            key={"ssh" + mapping}
                            label="SSH"
                            command={`ssh -N -o ExitOnForwardFailure=yes -L ${mapping} ${target}`}
                        />
                        {rex && (
                            <Command
                                key={"rex" + mapping}
                                label="Rex"
                                command={`rex -S ssh://${target} forward new -L ${mapping}`}
                            />
                        )}
                    </>
                ) : (
                    <p role="status">Enter a port from 1 to 65535 in both fields.</p>
                )}
            </div>
        </dialog>
    );
}
