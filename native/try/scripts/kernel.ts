// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// What the Try page runs, from the build's environment, as a Vite plugin
// (tryKernelPlugin()) that answers the virtual module "virtual:try-kernel":
//
//   kernelUrl   the UP kernel: KW_KERNEL=<file> (the base bundle unkernel.wasm,
//               kernel/tools/bundle.mjs) without its SMP patch section
//               (js/core/kpatch.ts withoutSmpPatch()), a
//               hashed asset of the build (the dev server serves it at /_kernel/unkernel.wasm)
//   kernelSmpUrl the SMP kernel reconstructed from the patch, if present
//   distros     the images: KW_DISTROS=<dir> holds distros.json
//               (guest/tools/distros-json.mjs: name, file, size, sha256,
//               image id); the files need not exist here, since they are on
//               the CDN KW_DISTROS_URL=<url/>: <url>distros/<name>-<first 16
//               hex of sha256>.erofs (the page's servedName scheme). Nothing is
//               copied into dist/. The page reads them with plain CORS Range
//               requests (js/core/block.ts HttpBase): the CDN must allow GET
//               with Range from the page's origin and expose Content-Range
//               and ETag.
//   linux       the kernel's release, from the bundle's banner
//
// A slim, self-contained version of web/scripts/kernel.ts: no local image
// serving, no release mirror, no GL or Vulkan.
//
// Checks: KW_TRY_DEBIAN_SHA256=<64 hex>, when set, must equal the debian
// entry's sha256 (and it is required when KW_TRY_ORIGIN is set: a gateway
// build ships the image that was boot-tested).
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { readFile, stat } from "node:fs/promises";
import { copyFileSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import type { Plugin } from "vite";
import { smpKernelFromBundle, withoutSmpPatch } from "../../../js/core/kpatch.ts";

const ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const IMAGE_RE = /^([a-z0-9]+)\.(erofs|ext4)$/;
const KERNEL_DEV_PATH = "/_kernel/unkernel.wasm";
const SMP_DEV_PATH = "/_kernel/unkernel-smp.wasm";

/** One distro image the page offers (the virtual module's `distros`). */
export interface TryDistro {
	name: string;
	/** On the CDN: <KW_DISTROS_URL>distros/<name>-<sha256 prefix>.erofs. */
	url: string;
	size: number;
	sha256: string;
	/** Its /usr/lib/kw-image, from distros.json. */
	segmented?: boolean;
	imageId?: string;
}

export interface TrySource {
	/** The base bundle's path and its UP kernel's bytes. */
	base: string;
	kernel: Uint8Array;
	smp: Uint8Array | null;
	/** The bundle's Linux release (its banner). */
	linux: string;
	distros: TryDistro[];
	distrosUrl: string;
}

interface IndexEntry { segmented?: boolean; name: string; file: string; size: number; sha256: string; image?: string | null }

const log = (m: string) => console.log(`[try-kernel] ${m}`);
const rel = (f: string) => { const r = path.relative(ROOT, f); return r.startsWith("..") ? f : r; };
const banner = (bytes: Uint8Array) => /Linux version (\S+)/.exec(Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength).toString("latin1"))?.[1] ?? "";
/** Debian first (the default), then by name. */
const byName = (a: { name: string }, b: { name: string }) => (a.name === "debian" ? -1 : b.name === "debian" ? 1 : a.name.localeCompare(b.name));
/** A build's file name for an image: NAME-<16 hex digits of its sha256>.erofs (or .ext4), as the page's /distros/ names them. */
export const servedName = (d: { name: string; sha256: string; file: string }) => `${d.name}-${d.sha256.slice(0, 16)}${path.extname(d.file)}`;

/** KW_DISTROS_URL as an http(s) URL with a trailing slash. */
function distrosUrl(): string {
	const v = (process.env.KW_DISTROS_URL ?? "").trim();
	if (!v) throw new Error("KW_DISTROS_URL=<url/> is required: the images are served from a CDN, never from the page (see scripts/kernel.ts)");
	let u: URL;
	try { u = new URL(v); } catch { throw new Error(`KW_DISTROS_URL=${v}: not a URL`); }
	if (u.protocol !== "https:" && u.protocol !== "http:") throw new Error(`KW_DISTROS_URL=${v}: not an http(s) URL`);
	return u.href.endsWith("/") ? u.href : `${u.href}/`;
}

/** This checkout's include/kw_emu.h KW_ABI_VERSION. */
async function wantAbi(): Promise<number> {
	const h = await readFile(`${ROOT}include/kw_emu.h`, "utf8");
	const want = Number(/^#define KW_ABI_VERSION (\d+)$/m.exec(h)?.[1]);
	if (!Number.isInteger(want)) throw new Error("include/kw_emu.h: no KW_ABI_VERSION");
	return want;
}

/** The images as KW_DISTROS/distros.json lists them, checked (shape, hashes), on the CDN. */
async function readDistros(dir: string, base: string): Promise<TryDistro[]> {
	const file = path.join(dir, "distros.json");
	let j: { abi?: unknown; distros?: unknown };
	try { j = JSON.parse(await readFile(file, "utf8")) as typeof j; }
	catch (e) { throw new Error(`KW_DISTROS: cannot read ${file} (guest/tools/distros-json.mjs makes it): ${(e as Error).message}`); }
	if (!Array.isArray(j.distros) || !j.distros.length) throw new Error(`${rel(file)} lists no images`);
	const want = await wantAbi();
	if (j.abi !== want) log(`warning: ${rel(file)} says kwemu ABI ${String(j.abi ?? "unknown")}, this checkout's include/kw_emu.h has ${want}`);
	const out: TryDistro[] = [];
	for (const d of j.distros as IndexEntry[]) {
		const m = IMAGE_RE.exec(String(d.file));
		if (!m || m[1] !== d.name || !Number.isSafeInteger(d.size) || d.size <= 0 || !/^[0-9a-f]{64}$/.test(String(d.sha256)))
			throw new Error(`${rel(file)}: a bad entry ${JSON.stringify(d)}`);
		out.push({ name: d.name, url: `${base}distros/${servedName(d)}`, size: d.size, sha256: d.sha256, ...(d.segmented === true ? { segmented: true } : {}), ...(d.image ? { imageId: d.image } : {}) });
	}
	return out.sort(byName);
}

let once: Promise<TrySource> | undefined;

/** The page's kernel and images from the environment (once per process); logs the choice. */
export function trySource(): Promise<TrySource> {
	return (once ??= (async () => {
		const kk = process.env.KW_KERNEL, kd = process.env.KW_DISTROS;
		if (!kk) throw new Error("KW_KERNEL=<file> is required: the base bundle unkernel.wasm (kernel/build.sh base)");
		if (!kd) throw new Error("KW_DISTROS=<dir> is required: the directory holding distros.json");
		const base = path.resolve(kk);
		if (!(await stat(base).catch(() => null))?.isFile()) throw new Error(`KW_KERNEL=${kk}: no such file`);
		const bytes = new Uint8Array(await readFile(base));
		if (bytes[0] !== 0 || bytes[1] !== 0x61 || bytes[2] !== 0x73 || bytes[3] !== 0x6d) throw new Error(`${rel(base)}: not a wasm module`);
		const kernel = withoutSmpPatch(bytes);
		const smp = kernel === bytes ? null : (await smpKernelFromBundle(bytes)) ?? null;
		if (kernel !== bytes && !smp) throw new Error(`${rel(base)}: the SMP patch did not produce a kernel`);
		const url = distrosUrl();
		const distros = await readDistros(path.resolve(kd), url);
		const expected = (process.env.KW_TRY_DEBIAN_SHA256 ?? "").trim();
		if (process.env.KW_TRY_ORIGIN && !expected) throw new Error("Set KW_TRY_DEBIAN_SHA256 to the full SHA-256 of the boot-tested Debian image before building for the gateway (KW_TRY_ORIGIN)");
		if (expected) {
			if (!/^[a-f0-9]{64}$/.test(expected)) throw new Error("KW_TRY_DEBIAN_SHA256: not 64 hex digits");
			const debian = distros.find((d) => d.name === "debian");
			if (debian?.sha256 !== expected) throw new Error(`Try Sandbox Debian image mismatch: expected ${expected}, distros.json has ${debian?.sha256 ?? "no debian entry"}`);
		}
		const s: TrySource = { base, kernel, smp, linux: banner(bytes), distros, distrosUrl: url };
		log(`kernel ${rel(base)} (Linux ${s.linux || "?"}, UP ${(kernel.length / 1048576).toFixed(1)} MiB${smp ? `, SMP ${(smp.length / 1048576).toFixed(1)} MiB` : ""}); images on ${url}`);
		for (const d of distros) log(`  ${d.name}: ${d.url} (${(d.size / 1048576).toFixed(1)} MiB${d.imageId ? `, ${d.imageId}` : ""})`);
		return s;
	})());
}

/** The build-time constants (vite.config.ts `define`): the gateway's origin and the Wisp servers. */
export function tryDefines(): Record<string, string> {
	const origin = (process.env.KW_TRY_ORIGIN ?? "").trim().replace(/\/+$/, "");
	if (origin && !/^https?:\/\/[^/]+$/.test(origin)) throw new Error(`KW_TRY_ORIGIN=${origin}: not an http(s) origin`);
	const wisp = (process.env.KW_WISP ?? "/wisp/").split(",").map((s) => s.trim()).filter(Boolean);
	const repoLayer = execFileSync("python3", [path.join(ROOT, "guest/tools/mkcpio.py"),
		path.join(ROOT, "native/try/repo-initramfs"), "/dev/stdout"]);
	const temp = mkdtempSync(path.join(tmpdir(), "try-profile-init-"));
	let profileLayer: Buffer;
	try {
		copyFileSync(path.join(ROOT, "guest/base/initramfs/init"), path.join(temp, "init"));
		writeFileSync(path.join(temp, "kw-profile-required"), "");
		profileLayer = execFileSync("python3", [path.join(ROOT, "guest/tools/mkcpio.py"), temp, "/dev/stdout"]);
	} finally { rmSync(temp, {recursive: true, force: true}); }
	return { __KW_PROFILE_INIT__: JSON.stringify(profileLayer.toString("base64")), __KW_REPO_LAYER__: JSON.stringify(repoLayer.toString("base64")), __KW_TRY_ORIGIN__: JSON.stringify(origin), __KW_WISP__: JSON.stringify(wisp) };
}

/** The virtual module "virtual:try-kernel" (src/env.d.ts declares it), and the dev server's kernel file. */
export function tryKernelPlugin(): Plugin {
	const id = "virtual:try-kernel", resolved = `\0${id}`;
	return {
		name: "try:kernel",
		transformIndexHtml() {
			return [{ tag: "link", attrs: { rel: "preconnect", href: new URL(distrosUrl()).origin, crossorigin: "anonymous" }, injectTo: "head-prepend" }];
		},
		configureServer(server) {
			server.middlewares.use((req, res, next) => {
				const route = (req.url ?? "").split("?")[0];
				if (route !== KERNEL_DEV_PATH && route !== SMP_DEV_PATH) return next();
				trySource().then((s) => {
					const kernel = route === SMP_DEV_PATH ? s.smp : s.kernel;
					if (!kernel) { res.writeHead(404); res.end(); return; }
					res.writeHead(200, { "content-type": "application/wasm", "cache-control": "no-cache", "content-length": String(kernel.length),
						"cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp", "cross-origin-resource-policy": "same-origin" });
					res.end(Buffer.from(kernel.buffer, kernel.byteOffset, kernel.byteLength));
				}, (e: unknown) => { res.writeHead(500, { "content-type": "text/plain" }); res.end(`${(e as Error).message}\n`); });
			});
		},
		resolveId: (source) => (source === id ? resolved : null),
		// dist/guests.json: the catalog the welcome page's Try menu and deploy-page.sh read, { <name>: { disk, size, kernel? } }:
		// the Linux images, and with KW_TRY_BSD_MANIFEST=<file> (a JSON object keyed by freebsd, openbsd or netbsd with the
		// CDN-relative `disk` (distros/<name>-<16 hex>.img) and `kernel` (kernels/<name>-<16 hex>.wasm) paths and the disk's
		// `size`) the standalone BSD consoles, as web/vite.config.ts wrote it before this project existed.
		async generateBundle() {
			const s = await trySource();
			const catalog: Record<string, { disk: string; size: number; segmented?: boolean; kernel?: string; kernelSmp?: string }> = {};
			for (const d of s.distros) catalog[d.name] = { disk: d.url, size: d.size, segmented: d.segmented };
			const consoles = process.env.KW_TRY_BSD_MANIFEST;
			if (consoles) {
				const listed = JSON.parse(await readFile(consoles, "utf8")) as Record<string, { disk: string; size: number; kernel: string; segmented?: boolean }>;
				for (const [name, guest] of Object.entries(listed)) {
					if (!["freebsd", "openbsd", "netbsd"].includes(name)
						|| !new RegExp(`^distros/${name}-[a-f0-9]{16}\\.img$`).test(guest.disk)
						|| !new RegExp(`^kernels/${name}-[a-f0-9]{16}\\.wasm$`).test(guest.kernel)
						|| !Number.isSafeInteger(guest.size) || guest.size <= 0)
						throw new Error(`KW_TRY_BSD_MANIFEST: invalid console image for ${name}`);
					catalog[name] = { disk: new URL(guest.disk, s.distrosUrl).href, kernel: new URL(guest.kernel, s.distrosUrl).href, size: guest.size, segmented: guest.segmented === true };
					if (name === "freebsd") {
						const module = await readFile(process.env.KW_TRY_FREEBSD_SMP_KERNEL ?? path.join(ROOT, "vendor/build/freebsd/freebsd-mp32.wasm"));
						const hash = createHash("sha256").update(module).digest("hex").slice(0, 16);
						const fileName = `assets/freebsd-smp-${hash}.wasm`;
						this.emitFile({type: "asset", fileName, source: module});
						catalog[name].kernelSmp = fileName;
					}
				}
			}
			this.emitFile({ type: "asset", fileName: "guests.json", source: JSON.stringify(catalog) });
		},
		async load(source) {
			if (source !== resolved) return null;
			const s = await trySource();
			const kernel = this.environment.mode === "dev"
				? `new URL(${JSON.stringify(KERNEL_DEV_PATH)}, globalThis.location.href)`
				: `new URL(import.meta.ROLLUP_FILE_URL_${this.emitFile({ type: "asset", name: "unkernel.wasm", source: s.kernel })}, import.meta.url)`;
			let smp = "null";
			if (s.smp) {
				smp = this.environment.mode === "dev"
					? `new URL(${JSON.stringify(SMP_DEV_PATH)}, globalThis.location.href)`
					: `new URL(import.meta.ROLLUP_FILE_URL_${this.emitFile({ type: "asset", name: "unkernel-smp.wasm", source: s.smp })}, import.meta.url)`;
			}
			return [
				`export const kernelUrl = ${kernel};`,
				`export const kernelSmpUrl = ${smp};`,
				`export const distros = ${JSON.stringify(s.distros)};`,
				`export const linux = ${JSON.stringify(s.linux)};`,
				`export const kernelSha256 = ${JSON.stringify(createHash("sha256").update(s.kernel).digest("hex"))};`,
			].join("\n");
		},
	};
}
