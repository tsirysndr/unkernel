// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { FsError, type Fs, type FsAttr, type FsDirEntry, type FsFile, type FsSetAttr } from "../../../../js/core/fs.ts";

type Entry = FileSystemFileHandle | FileSystemDirectoryHandle;
const errors: Record<string, string> = {
    NotFoundError: "ENOENT", NotAllowedError: "EACCES", SecurityError: "EACCES",
    InvalidModificationError: "ENOTEMPTY", NoModificationAllowedError: "EBUSY",
    QuotaExceededError: "ENOSPC", NotSupportedError: "EOPNOTSUPP",
};

async function browserCall<T>(operation: () => Promise<T>): Promise<T> {
    try { return await operation(); }
    catch (error) {
        if (error instanceof DOMException) throw new FsError(errors[error.name] ?? "EIO", error.message);
        throw error;
    }
}

export function directoryFs(root: FileSystemDirectoryHandle, writable: boolean): Fs {
    // Each browser writer commits a replacement on close. Serialize edits so
    // two guest descriptors cannot replace each other's changes.
    let pending = Promise.resolve();
    function edit<T>(operation: () => Promise<T>): Promise<T> {
        if (!writable) throw new FsError("EROFS");
        const next = pending.then(() => browserCall(operation));
        pending = next.then(() => {}, () => {});
        return next;
    }
    async function parent(path: string) {
        const parts = path.split("/").slice(1);
        if (!path.startsWith("/") || parts.some(part => !part || part === "." || part === ".." || /[\\\0]/.test(part)))
            throw new FsError("EINVAL");
        const name = parts.pop()!;
        let directory = root;
        for (const part of parts) {
            try { directory = await directory.getDirectoryHandle(part); }
            catch (error) {
                if (error instanceof DOMException && error.name === "TypeMismatchError") throw new FsError("ENOTDIR");
                throw error;
            }
        }
        return { directory, name };
    }
    async function lookup(path: string): Promise<Entry> {
        if (path === "/") return root;
        const { directory, name } = await parent(path);
        try { return await directory.getFileHandle(name); }
        catch (error) {
            if (!(error instanceof DOMException && error.name === "TypeMismatchError")) throw error;
            return directory.getDirectoryHandle(name);
        }
    }
    // The browser exposes lastModified but has no utimes operation. Keep guest
    // timestamps for this mount without rewriting the user's file contents.
    const mountedAt = Date.now();
    const times = new Map<string, { hostMtime: number; size: number; atimeMs: number; mtimeMs: number }>();
    async function pathOf(entry: Entry) {
        const parts = await root.resolve(entry);
        if (!parts) throw new FsError("ESTALE");
        return "/" + parts.join("/");
    }
    async function hostAttr(entry: Entry): Promise<FsAttr & { mtimeMs: number; size: number }> {
        if (entry.kind === "directory") return { type: "dir", mode: writable ? 0o755 : 0o555, mtimeMs: mountedAt, size: 0 };
        const file = await entry.getFile();
        return { type: "file", size: file.size, mtimeMs: file.lastModified, mode: writable ? 0o644 : 0o444 };
    }
    async function attr(entry: Entry, path?: string): Promise<FsAttr> {
        const host = await hostAttr(entry);
        if (!times.size) return host;
        const key = path ?? await pathOf(entry);
        const saved = times.get(key);
        if (saved && saved.hostMtime === host.mtimeMs && saved.size === host.size)
            return { ...host, atimeMs: saved.atimeMs, mtimeMs: saved.mtimeMs };
        if (saved) times.delete(key);
        return host;
    }
    async function changeFile(entry: FileSystemFileHandle, action: (stream: FileSystemWritableFileStream) => Promise<void>) {
        const stream = await entry.createWritable({ keepExistingData: true, mode: "exclusive" } as FileSystemCreateWritableOptions);
        try { await action(stream); await stream.close(); }
        catch (error) { await stream.abort().catch(() => {}); throw error; }
    }
    async function setAttr(entry: Entry, attrs: FsSetAttr, path?: string) {
        if (attrs.mode !== undefined || attrs.uid !== undefined || attrs.gid !== undefined) throw new FsError("EOPNOTSUPP");
        const key = path ?? await pathOf(entry);
        if (attrs.size !== undefined) {
            if (entry.kind !== "file") throw new FsError("EISDIR");
            const size = attrs.size;
            await changeFile(entry, stream => stream.truncate(size));
            times.delete(key);
        }
        if (attrs.atimeMs === undefined && attrs.mtimeMs === undefined) return;
        const host = await hostAttr(entry);
        const prior = times.get(key);
        const saved = prior?.hostMtime === host.mtimeMs && prior.size === host.size ? prior : undefined;
        times.set(key, {
            hostMtime: host.mtimeMs, size: host.size,
            atimeMs: attrs.atimeMs ?? saved?.atimeMs ?? host.mtimeMs,
            mtimeMs: attrs.mtimeMs ?? saved?.mtimeMs ?? host.mtimeMs,
        });
    }
    function fileHandle(entry: FileSystemFileHandle, canWrite: boolean): FsFile {
        return {
            getattr: () => browserCall(() => attr(entry)),
            read: (offset, length) => browserCall(async () =>
                new Uint8Array(await (await entry.getFile()).slice(offset, offset + length).arrayBuffer())),
            ...(canWrite && {
                write: (offset: number, bytes: Uint8Array) => edit(async () => {
                    await changeFile(entry, stream => stream.write({ type: "write", position: offset, data: new Uint8Array(bytes) }));
                    if (times.size) times.delete(await pathOf(entry));
                    return bytes.length;
                }),
                setattr: (attrs: FsSetAttr) => edit(() => setAttr(entry, attrs)),
            }),
        };
    }
    async function unused(path: string) {
        try { await lookup(path); }
        catch (error) { if (error instanceof DOMException && error.name === "NotFoundError") return; throw error; }
        throw new FsError("EEXIST");
    }
    return {
        getattr: path => browserCall(async () => attr(await lookup(path), path)),
        readdir: path => browserCall(async () => {
            const entry = await lookup(path);
            if (entry.kind !== "directory") throw new FsError("ENOTDIR");
            const entries: FsDirEntry[] = [];
            for await (const handle of (entry as FileSystemDirectoryHandle & { values(): AsyncIterable<Entry> }).values())
                entries.push({ name: handle.name, type: handle.kind === "directory" ? "dir" : "file" });
            return entries;
        }),
        open: (path, flags) => browserCall(async () => {
            const entry = await lookup(path);
            if (entry.kind !== "file") throw new FsError("EISDIR");
            if ((flags.write || flags.truncate) && !writable) throw new FsError("EROFS");
            if (flags.truncate) await edit(() => setAttr(entry, { size: 0 }, path));
            return fileHandle(entry, flags.write);
        }),
        create: path => edit(async () => {
            const { directory, name } = await parent(path);
            await unused(path);
            return fileHandle(await directory.getFileHandle(name, { create: true }), true);
        }),
        mkdir: path => edit(async () => {
            const { directory, name } = await parent(path);
            await unused(path);
            await directory.getDirectoryHandle(name, { create: true });
        }),
        remove: (path, dir) => edit(async () => {
            const entry = await lookup(path);
            if (dir !== (entry.kind === "directory")) throw new FsError(dir ? "ENOTDIR" : "EISDIR");
            const { directory, name } = await parent(path);
            await directory.removeEntry(name);
            times.delete(path);
        }),
        rename: (from, to) => edit(async () => {
            const entry = await lookup(from) as Entry & { move?(dir: FileSystemDirectoryHandle, name: string): Promise<void> };
            if (!entry.move) throw new FsError("EOPNOTSUPP");
            const { directory, name } = await parent(to);
            await entry.move(directory, name);
            if (from === to) return;
            times.delete(to);
            for (const [key, saved] of [...times]) {
                if (key === from || key.startsWith(from + "/")) {
                    times.delete(key);
                    times.set(to + key.slice(from.length), saved);
                }
            }
        }),
        setattr: (path, attrs) => edit(async () => setAttr(await lookup(path), attrs, path)),
    };
}
