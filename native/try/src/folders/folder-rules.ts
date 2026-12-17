// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import ignore from "ignore";
import { FsError, type Fs } from "../../../../js/core/fs.ts";
import type { KernelHandle } from "../../../../js/core/instance.ts";
import { directoryFs } from "./directory-fs.ts";

export function folderRules(text: string) {
    const matcher = ignore();
    const local = new Map<string, string>();
    for (const line of text.split(/\r?\n/)) {
        if (!/^:local(?:\s|$)/.test(line)) {
            matcher.add(line);
            continue;
        }
        const path = line.slice(6).trim().replace(/\/$/, "");
        const parts = path.slice(1).split("/");
        if (!path.startsWith("/") || parts.some(part => !part || part === "." || part === ".." || /[\\*?\[\]\x00-\x1f]/.test(part)))
            throw new Error(".unkernelignore: use a literal directory path, for example :local /node_modules/");
        if (path.toLowerCase() === "/.unkernelignore") throw new Error(".unkernelignore cannot redirect itself.");
        local.set(path.toLowerCase(), path);
    }
    for (const path of local.keys()) {
        for (let i = path.indexOf("/", 1); i !== -1; i = path.indexOf("/", i + 1)) {
            const ancestor = path.slice(0, i);
            if (local.has(ancestor) || matcher.ignores(ancestor.slice(1) + "/"))
                throw new Error(".unkernelignore: a redirected directory has an ignored or redirected parent: " + path);
        }
    }
    return { matcher, local };
}

// A redirect is a guest-visible symlink. After resolving it, Linux performs
// all dependency I/O on its own filesystem, including on a read-only share.
export function applyFolderRules(base: Fs, rules: ReturnType<typeof folderRules>, storage: string): Fs {
    const { matcher, local } = rules;
    const hidden = (path: string, dir: boolean) =>
        path !== "/" && matcher.ignores(path.slice(1) + (dir ? "/" : ""));
    function check(path: string, dir: boolean) {
        if (hidden(path, dir)) throw new FsError("ENOENT");
        // Descendants of virtual links must never reach the host adapter, even
        // if a client walks them directly instead of following the guest link.
        const lower = path.toLowerCase();
        for (const key of local.keys()) {
            if (lower === key || lower.startsWith(key + "/")) throw new FsError("EBUSY");
        }
    }
    function writablePath(path: string) {
        if (path.toLowerCase() === "/.unkernelignore") throw new FsError("EROFS");
    }
    async function visibleAttr(path: string) {
        check(path, false);
        const attr = await base.getattr(path);
        check(path, attr.type === "dir");
        return attr;
    }
    function target(path: string) {
        const suffix = local.get(path.toLowerCase());
        return suffix ? storage + suffix : undefined;
    }
    async function entries(path: string) {
        check(path, true);
        return base.readdir(path);
    }
    async function checkMove(from: string, to: string, dir: boolean) {
        check(from, dir);
        check(to, dir);
        if (!dir) return;
        for (const key of local.keys()) {
            if (key.startsWith(from.toLowerCase() + "/") || key.startsWith(to.toLowerCase() + "/")) throw new FsError("EBUSY");
        }
        // Moving an ancestor must not carry hidden files to a visible path.
        for (const entry of await base.readdir(from))
            await checkMove(from + "/" + entry.name, to + "/" + entry.name, entry.type === "dir");
    }
    return {
        getattr: async path => {
            const link = target(path);
            return link ? { type: "symlink", size: new TextEncoder().encode(link).length } : visibleAttr(path);
        },
        readdir: async path => {
            const prefix = path === "/" ? "/" : path + "/";
            const visible = (await entries(path)).filter(entry => !target(prefix + entry.name) && !hidden(prefix + entry.name, entry.type === "dir"));
            for (const name of local.values()) {
                const i = name.lastIndexOf("/");
                if (name.slice(0, i + 1).toLowerCase() === prefix.toLowerCase())
                    visible.push({ name: name.slice(i + 1), type: "symlink" });
            }
            return visible;
        },
        readlink: path => {
            const link = target(path);
            if (!link) throw new FsError("EINVAL");
            return link;
        },
        open: async (path, flags) => {
            if (flags.write || flags.truncate) writablePath(path);
            await visibleAttr(path);
            return base.open(path, flags);
        },
        create: (path, mode) => { writablePath(path); check(path, false); return base.create!(path, mode); },
        mkdir: (path, mode) => { check(path, true); return base.mkdir!(path, mode); },
        remove: async (path, dir) => {
            writablePath(path);
            await visibleAttr(path);
            for (const key of local.keys()) if (key.startsWith(path.toLowerCase() + "/")) throw new FsError("EBUSY");
            return base.remove!(path, dir);
        },
        rename: async (from, to) => {
            writablePath(from);
            writablePath(to);
            const attr = await visibleAttr(from);
            await checkMove(from, to, attr.type === "dir");
            // Renaming a file over an existing directory-only exclusion must
            // not replace that hidden directory.
            if (hidden(to, true) && !hidden(to, false)) {
                try { if ((await base.getattr(to)).type === "dir") throw new FsError("EBUSY"); }
                catch (error) { if (!(error instanceof FsError && error.code === "ENOENT")) throw error; }
            }
            return base.rename!(from, to);
        },
        setattr: async (path, attrs) => { writablePath(path); await visibleAttr(path); return base.setattr!(path, attrs); },
    };
}

export async function configuredFolder(vm: KernelHandle, handle: FileSystemDirectoryHandle, writable: boolean, name: string) {
    const base = directoryFs(handle, writable);
    let config: FileSystemFileHandle;
    try { config = await handle.getFileHandle(".unkernelignore"); }
    catch (error) {
        if (error instanceof DOMException && error.name === "NotFoundError") return base;
        throw error;
    }
    const rules = folderRules(await (await config.getFile()).text());
    let storage = "";
    if (rules.local.size) {
        for (const path of rules.local.values()) {
            const parent = path.slice(0, path.lastIndexOf("/")) || "/";
            if ((await base.getattr(parent)).type !== "dir") throw new Error("Missing redirect parent: " + parent);
        }
        const setup = 'set -eu; umask 077; cd "$HOME"; base="$(pwd -P)/.local/share/unkernel/mounts/$1"; shift; for p do mkdir -p "$base$p"; done; printf "%s" "$base"';
        const result = await vm.exec("/bin/sh", ["-c", setup, "local-folders", name, ...rules.local.values()], { user: "user", timeout: 120000 });
        if (result.exitCode !== 0 || !result.stdout.startsWith("/")) throw new Error(result.stderr.trim() || "Could not prepare sandbox directories");
        storage = result.stdout;
    }
    return applyFolderRules(base, rules, storage);
}
