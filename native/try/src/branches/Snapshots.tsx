// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import { saveSnapshot, snapshotDate } from "./local-snapshot.ts";
import type { ToolbarActions } from "./branch-toolbar.ts";

export function Snapshots({
    link,
    system,
    capture,
    restoreSnapshot,
    close,
}: {
    link: string;
    system: string;
    capture: ToolbarActions["capture"];
    restoreSnapshot: ToolbarActions["restoreSnapshot"];
    close: () => void;
}) {
    const dialog = useRef<HTMLDialogElement>(null);
    const [date, setDate] = useState<number>();
    const [busy, setBusy] = useState("Loading…");
    const [confirm, setConfirm] = useState(false);
    const [error, setError] = useState("");
    useEffect(() => {
        dialog.current?.showModal();
        snapshotDate(link)
            .then(setDate, (e) => setError(String(e)))
            .finally(() => setBusy(""));
    }, [link]);
    async function run(restore: boolean) {
        setBusy(restore ? "Restoring…" : "Saving…");
        setError("");
        try {
            if (restore) {
                await restoreSnapshot();
                close();
            } else {
                await saveSnapshot(link, await capture());
                setDate(await snapshotDate(link));
                setConfirm(false);
            }
        } catch (e) {
            setError(String(e));
        } finally {
            setBusy("");
        }
    }
    return (
        <dialog
            ref={dialog}
            className="branch-dialog forward-dialog"
            aria-labelledby="snapshot-heading"
            onCancel={(e) => {
                if (busy) e.preventDefault();
            }}
            onClose={close}
        >
            <header>
                <h2 id="snapshot-heading">Sandbox snapshot</h2>
                <button disabled={!!busy} aria-label="Close" onClick={close}>
                    ×
                </button>
            </header>
            <div className="forward-content whitespace-normal px-[18px] py-4">
                <p>{date ? "Saved " + new Date(date).toLocaleString() : "Save a snapshot in this browser."}</p>
                <p>
                    {system === "linux"
                        ? "Includes files and running programs."
                        : "Includes files. BSD boots fresh on restore."}
                </p>
                {confirm ? (
                    <>
                        <p>
                            Roll this sandbox back to the saved snapshot? Later changes and current terminal sessions
                            will be lost.
                        </p>
                        <button disabled={!!busy} onClick={() => void run(true)}>
                            Restore snapshot
                        </button>
                        <button disabled={!!busy} onClick={() => setConfirm(false)}>
                            Cancel
                        </button>
                    </>
                ) : (
                    <>
                        <button disabled={!!busy} onClick={() => void run(false)}>
                            {date ? "Replace snapshot" : "Save snapshot"}
                        </button>
                        <button disabled={!!busy || !date} onClick={() => setConfirm(true)}>
                            Restore…
                        </button>
                    </>
                )}
                <p role="status">{busy || error}</p>
            </div>
        </dialog>
    );
}
