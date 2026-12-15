// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

// The worker retains retired BSD base images as hard links in its image directory.
export function bsdBase(image, digest) {
	if (!image || !["freebsd", "netbsd", "openbsd"].includes(image.system) || !digest || image.digest === digest)
		return image;
	if (typeof digest !== "string" || !/^[a-f0-9]{64}$/.test(digest)) throw new Error("invalid saved BSD base digest");
	return { ...image, uri: undefined, path: image.system + "-" + digest + ".img", digest };
}

export function savedBsdBase(image, sql) {
	if (!image || !["freebsd", "netbsd", "openbsd"].includes(image.system)) return image;
	const [table] = sql.exec("SELECT 1 FROM sqlite_master WHERE type='table' AND name='disk_meta'");
	if (!table) return image;
	const [disk] = sql.exec("SELECT base FROM disk_meta WHERE id=1");
	return bsdBase(image, disk?.base);
}
