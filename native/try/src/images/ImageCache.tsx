// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { useEffect, useRef, useState } from "react";
import {
    cachedImageBytes,
    compactImage,
    imageCacheName,
    imageDownloadBytes,
    olderImageCaches,
    saveImage,
    type CacheImage,
} from "../../../../js/web/image-cache.ts";
import { removeImageCache } from "../../../../js/web/shared-parts.ts";
import "./image-cache.css";

const gib = (n: number) => (n / 2 ** 30).toFixed(2) + " GiB";

export function ImageCache({ image, distro, label }: { image: CacheImage; distro: string; label?: string }) {
    const dialog = useRef<HTMLDialogElement>(null);

    const job = useRef<AbortController | null>(null);

    const [bytes, setBytes] = useState(0);

    const [busy, setBusy] = useState(false),
        [error, setError] = useState("");

    const [available, setAvailable] = useState<number>();

    const [older, setOlder] = useState<string[]>([]);

    const key = imageCacheName(image);

    async function refresh() {
        setBytes(await cachedImageBytes(image));
        setOlder(await olderImageCaches(image));
        const quota = await navigator.storage?.estimate?.().catch(() => undefined);
        if (quota?.quota !== undefined && quota.usage !== undefined)
            setAvailable(Math.max(0, quota.quota - quota.usage));
    }

    async function download(automatic = false) {
        if (job.current) return;
        const ctl = new AbortController();
        job.current = ctl;
        setBusy(true);
        setError("");
        try {
            if (!automatic) localStorage.setItem(key, "download");
            await navigator.locks.request(key, { signal: ctl.signal }, async () => {
                const preference = localStorage.getItem(key);
                if (preference === "paused" || (!automatic && preference !== "download")) return;
                if (automatic) {
                    const cached = await cachedImageBytes(image);
                    setBytes(cached);
                    if (cached === image.size) return;
                    const estimate = await navigator.storage?.estimate?.();
                    // Leave the writable guest disk and snapshots room to grow.
                    if (
                        estimate?.quota === undefined ||
                        estimate.usage === undefined ||
                        estimate.quota - estimate.usage < await imageDownloadBytes(image) + 256 * 2 ** 20
                    )
                        return;
                }
                await saveImage(image, ctl.signal, setBytes, undefined, undefined, automatic ? "background" : "normal");
                localStorage.removeItem(key);
            });
        } catch (e) {
            if (!ctl.signal.aborted) {
                setError(
                    e instanceof DOMException && e.name === "QuotaExceededError"
                        ? "Browser storage is full. Free some space and resume."
                        : String((e as Error).message ?? e),
                );
            }
        } finally {
            if (job.current === ctl) {
                job.current = null;
                setBusy(false);
                void refresh().catch(() => {});
            }
        }
    }

    function pause() {
        localStorage.setItem(key, "paused");
        job.current?.abort();
    }

    async function remove(keys: string[]) {
        if (keys.includes(key)) pause();
        setError("");
        try {
            for (const target of keys) {
                localStorage.setItem(target, "paused");
                await navigator.locks.request(target, async () => {
                    await removeImageCache(target);
                });
            }
            await refresh();
        } catch (e) {
            setError(String(e));
        }
    }

    useEffect(() => {
        if (!globalThis.caches || !navigator.locks) {
            setError("This browser does not provide disk image caching.");
            return;
        }
        let mounted = true;
        const compact = new AbortController();
        void refresh()
            .then(() => {
                if (!mounted) return;
                void compactImage(image, compact.signal).catch(() => {});
                const preference = localStorage.getItem(key);
                if (preference === "download") void download();
                else if (
                    preference !== "paused" &&
                    !(navigator as Navigator & { connection?: { saveData?: boolean } }).connection?.saveData
                )
                    void download(true);
            })
            .catch((e) => setError(String(e)));

        const changed = (event: StorageEvent) => {
            if (event.key === key && (!event.newValue || event.newValue === "paused")) {
                job.current?.abort();
                void refresh().catch(() => {});
            }
        };

        window.addEventListener("storage", changed);
        return () => {
            mounted = false;
            compact.abort();
            window.removeEventListener("storage", changed);
            job.current?.abort();
        };
    }, [key]);

    const complete = bytes === image.size;
    const percent = Math.floor((bytes / image.size) * 100);
    return (
        <>
            <button
                type="button"
                id={label ? "try-tools-cache" : "try-cache"}
                className="image-cache-trigger"
                onClick={() => {
                    dialog.current?.showModal();
                    void refresh().catch((e) => setError(String(e)));
                }}
            >
                {label ? (busy ? `${label} ${percent}%` : complete ? `${label} cached` : `Cache ${label.toLowerCase()}`) : busy ? `Caching ${percent}%` : complete ? "Image cached" : "Cache this distro"}
            </button>
            <dialog className="image-cache-dialog" ref={dialog} aria-label={distro + " disk image cache"}>
                <header>
                    <strong>{distro} disk image</strong>
                    <button type="button" autoFocus aria-label="Close" onClick={() => dialog.current?.close()}>
                        ×
                    </button>
                </header>
                <p>
                    {gib(image.size)} read-only image
                    {available === undefined ? "" : " · " + gib(available) + " available"}
                </p>
                <progress value={bytes} max={image.size} aria-label="Disk image cached" />
                <p role="status">
                    {complete ? "Cached in this browser" : `${gib(bytes)} of ${gib(image.size)} cached`}
                </p>
                {error && <p role="alert">{error}</p>}
                <footer>
                    {busy ? (
                        <button type="button" onClick={pause}>
                            Pause
                        </button>
                    ) : (
                        !complete && (
                            <button
                                type="button"
                                disabled={!globalThis.caches || !navigator.locks}
                                onClick={() => void download()}
                            >
                                {bytes ? "Resume download" : "Download image"}
                            </button>
                        )
                    )}
                    {bytes > 0 && !busy && (
                        <button type="button" onClick={() => void remove([key])}>
                            Remove cached image
                        </button>
                    )}
                    {older.length > 0 && (
                        <button type="button" onClick={() => void remove(older)}>
                            Remove older versions ({older.length})
                        </button>
                    )}
                </footer>
            </dialog>
        </>
    );
}
