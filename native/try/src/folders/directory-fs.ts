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
    async function attr(entry: Entry): Promise<FsAttr> {
        if (entry.kind === "directory") return { type: "dir", mode: writable ? 0o755 : 0o555 };
        const file = await entry.getFile();
        return { type: "file", size: file.size, mtimeMs: file.lastModified, mode: writable ? 0o644 : 0o444 };
    }
    async function changeFile(entry: FileSystemFileHandle, action: (stream: FileSystemWritableFileStream) => Promise<void>) {
        const stream = await entry.createWritable({ keepExistingData: true, mode: "exclusive" } as FileSystemCreateWritableOptions);
        try { await action(stream); await stream.close(); }
        catch (error) { await stream.abort().catch(() => {}); throw error; }
    }
    async function setAttr(entry: Entry, attrs: FsSetAttr) {
        if (Object.keys(attrs).some(key => key !== "size")) throw new FsError("EOPNOTSUPP");
        if (attrs.size === undefined) return;
        if (entry.kind !== "file") throw new FsError("EISDIR");
        const size = attrs.size;
        await changeFile(entry, stream => stream.truncate(size));
    }
    function fileHandle(entry: FileSystemFileHandle, canWrite: boolean): FsFile {
        return {
            getattr: () => browserCall(() => attr(entry)),
            read: (offset, length) => browserCall(async () =>
                new Uint8Array(await (await entry.getFile()).slice(offset, offset + length).arrayBuffer())),
            ...(canWrite && {
                write: (offset: number, bytes: Uint8Array) => edit(async () => {
                    await changeFile(entry, stream => stream.write({ type: "write", position: offset, data: new Uint8Array(bytes) }));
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
        getattr: path => browserCall(async () => attr(await lookup(path))),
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
            if (flags.truncate) await edit(() => changeFile(entry, stream => stream.truncate(0)));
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
        }),
        rename: (from, to) => edit(async () => {
            const entry = await lookup(from) as Entry & { move?(dir: FileSystemDirectoryHandle, name: string): Promise<void> };
            if (!entry.move) throw new FsError("EOPNOTSUPP");
            const { directory, name } = await parent(to);
            await entry.move(directory, name);
        }),
        setattr: (path, attrs) => edit(async () => setAttr(await lookup(path), attrs)),
    };
}
