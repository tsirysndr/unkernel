// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// What this load runs, from the URL: ?distro=<name> (one of the build's
// images, debian by default), ?id=<link> (a sandbox to reopen, session.ts), ?jit=0 (kwemu's JIT
// tier off; on otherwise), ?mem=<MiB> (else the SDK's automatic choice),
// and ?cpus=<N> (two by default on browsers with SMP and spare host threads).
// The Wisp network of the build (KW_WISP), the data disk per
// sandbox link (boot.ts). Nothing is saved as a setting.
import { selectedRuntime } from "../environments/runtime.ts";
import legacyServices from "../services/legacy-image.json";
import previousDisks from "../../environments/previous-disks.json";
import layerCatalog from "../../environments/layers.json";
import type { CacheImage } from "../../../../js/web/image-cache.ts";
import devImages from "../../environments/images.json";
import layouts from "../images/debian-layouts.json";
import type { SharedDiskSource } from "../../../../js/web/shared-parts.ts";
import serviceImage from "../services/debian-image.json";
import { MAX_CPUS } from "../../../../js/core/cpu.ts";
import { webCpuBlocker } from "../../../../js/web/cpu.ts";
import { autoMemoryMiB } from "../../../../js/web/memory.ts";
import { distros as DISTROS, kernelUrl, kernelSmpUrl, linux } from "virtual:try-kernel";

export interface TryDistro {
    name: string;
    url: string;
    size: number;
    sha256: string;
    segmented?: boolean;
    sharedSources?: SharedDiskSource[];
    imageId?: string;
}

/** These images draw Neofetch on the serial login as well as on interactive PTYs. */
export function bannerOnPty(distro: TryDistro): boolean {
    return ["alpine", "arch", "debian", "fedora", "gentoo", "nixos", "slackware", "ubuntu"].includes(distro.name);
}

export interface TryConfig {
    kernelUrl: URL;
    kernelSmpUrl: URL | null;
    linux: string;
    /** The image this load boots. */
    distro: TryDistro;
    layer?: CacheImage;
    /** Why it is not the one asked for, or null. */
    distroWhy: string | null;
    runtime: ReturnType<typeof selectedRuntime>;
    dev: "rails" | "laravel" | "symfony" | "workerd" | "nix" | null;
    repository: string | null;
    repositoryMode: "clone" | "mount";
    /** The sandbox link the URL names (?id=), or null: a fresh sandbox. */
    id: string | null;
    jit: boolean;
    cpus: number;
    memMiB: number;
    memWhy: string;
    /** Logical size of the sparse Linux data disk, in GiB. */
    dataSizeGiB: number;
    bsdDiskGiB?: number;
    /** Where the data disk is kept: OPFS in worker mode (cross-origin isolated pages), else IndexedDB. */
    worker: boolean;
    wisp: string[];
    /** A coarse primary pointer (touch): the page focuses nothing by itself (the on-screen keyboard). */
    coarse: boolean;
    mobile: boolean;
}

export const DISTROS_OFFERED: readonly TryDistro[] = DISTROS;
const LINK_RE = /^[0-9a-f]{32}$/;

export function maxSandboxCpus(worker = true, bsd = false) {
    return worker && (bsd || kernelSmpUrl) && !webCpuBlocker({ worker: true })
        ? Math.max(1, Math.min(MAX_CPUS, navigator.hardwareConcurrency || 1)) : 1;
}

export const MAX_DISK_GIB = 64;
function integerResource(value: string | null, min: number, max: number) {
    const n = Number(value);
    return Number.isInteger(n) && n >= min && n <= max ? n : undefined;
}

export function readConfig(search: string = location.search): TryConfig {
    const url = new URLSearchParams(search);
    const savedLink = url.get("id");
    if (savedLink && LINK_RE.test(savedLink)) {
        try {
            const saved = JSON.parse(localStorage.getItem("try.resources." + savedLink) || "null");
            for (const key of ["cpus", "mem", "diskGiB"]) {
                if (typeof saved?.[key] === "number" && Number.isFinite(saved[key])) url.set(key, String(saved[key]));
            }
        } catch { /* Browser storage can be unavailable. */ }
    }
    const coarse = typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
    const mobile = coarse || /Mobi|Android|iPhone|iPad/.test(navigator.userAgent);
    const asked = url.get("distro") || "debian";
    let distro = DISTROS_OFFERED.find((d) => d.name === asked),
        distroWhy: string | null = null;
    if (!distro) {
        distro = DISTROS_OFFERED.find((d) => d.name === "debian") ?? DISTROS_OFFERED[0];
        if (!distro) throw new Error("this build has no distro image");
        distroWhy = `Distro ${asked} is unavailable. Choose an available image from the Try menu.`;
    }
    const runtime = selectedRuntime(url);
    const runtimeDisks = runtime?.id === "python" ? ["debian"] : runtime?.packages.length === 0 ? ["debian", "nixos"] : ["nixos"];
    if (url.has("runtime") && (!runtime || !runtimeDisks.includes(distro.name))) {
        distroWhy = "This runtime or version is unavailable. Choose a version from Development environments.";
    }
    const requested = url.get("dev");
    const dev = distro.name === "nixos" && requested === "nix" ? requested :
        distro.name === "debian" && (requested === "rails" || requested === "laravel" || requested === "symfony" || requested === "workerd") ? requested : null;
    const services = distro.name === "debian" && (url.get("profile") === "services" || url.get("services") === "clients");
    // A saved RAM snapshot refers to physical blocks in its original immutable disk.
    const legacyServiceDisk = services && (url.has("id") || Boolean(location.hash)) && !url.has("studioTools");
    const osBase = distro;
    if (dev) {
        const image = devImages[dev === "nix" ? "nix" : "web"];
        const filename = `${distro.name}-dev-${image.sha256.slice(0, 16)}.erofs`;
        distro = {...distro, ...image, segmented: true, url: new URL(filename, new URL(distro.url, location.href)).href};
    } else if (services) {
        const image = legacyServiceDisk ? legacyServices.image : serviceImage;
        const filename = `debian-services-${image.sha256.slice(0, 16)}.erofs`;
        distro = {
            ...distro,
            ...image,
            segmented: true,
            url: new URL(filename, new URL(distro.url, location.href)).href,
        };
    }
    const layers: Record<string, {base: string; file: string; size: number}> = layerCatalog;
    const profile = legacyServiceDisk ? legacyServices.layer : layers[services ? "services" : dev || ""];
    let layer: CacheImage | undefined;
    // Old checkpoint URLs carry a two-disk RAM layout. Fresh sessions and
    // new checkpoint links opt into the additional immutable disk.
    const layered = url.has("layers") ? url.get("layers") === "1" : !url.has("id") && !location.hash;
    if (profile && layered && dev !== "workerd") distro = osBase;
    // Restoring RAM requires precisely the disk used at capture. Older links
    // predate disk pins, so retain their original catalog when rolling images.
    const file = new URL(distro.url, location.href).pathname.split("/").pop()!;
    const stem = file.replace(/-[a-f0-9]{16}\.erofs$/, "");
    const previous: Record<string, { sha256: string; size: number; imageId?: string }[]> = previousDisks;
    const historyForImage = previous[stem] ?? [];
    const original = historyForImage[0];
    const pin = url.get("baseImage") ?? ((url.has("id") || location.hash) ? original?.sha256 : undefined);
    const old = historyForImage.find(image => image.sha256 === pin);
    const useOld = old && pin === old.sha256 && (!legacyServiceDisk || layered);
    if (useOld) {
        distro = {...distro, ...old, url: new URL(stem + "-" + old.sha256.slice(0, 16) + ".erofs", new URL(distro.url, location.href)).href};
    } else if (pin && pin !== distro.sha256 && !legacyServiceDisk) {
        throw Error("The base image saved with this sandbox is unavailable.");
    }
    if (profile && layered) {
        if (profile.base !== distro.sha256 && !useOld) throw Error("The profile was built for a different base image.");
        layer = { url: new URL(profile.file, new URL(distro.url, location.href)).href, size: profile.size };
    }
    if (search === location.search) {
        const current = new URL(location.href);
        if (original && original.sha256 !== distro.sha256 && !url.has("baseImage")) current.searchParams.set("baseImage", distro.sha256);
        if (layer && !url.has("layers")) current.searchParams.set("layers", "1");
        if (services && !legacyServiceDisk) current.searchParams.set("studioTools", "1");
        if (current.search !== search) history.replaceState(history.state, "", current);
    }
    const imageUrl = new URL(distro.url, location.href);
    const filename = imageUrl.pathname.split("/").pop()!;
    const disks: Record<string, { size: number; sources: Record<string, number[][]> }> = layouts;
    const layout = disks[filename];
    if (layout?.size === distro.size) {
        distro = {...distro, sharedSources: Object.entries(layout.sources).map(([file, runs]) => ({
            url: new URL(file, imageUrl).href, size: disks[file]!.size, runs,
        }))};
    }
    const memParam = integerResource(url.get("mem"), 64, 4096);
    const auto = autoMemoryMiB({ mobile });
    const id = url.get("id");
    const worker = url.get("worker") !== "0" && typeof Worker === "function" && crossOriginIsolated === true;
    const hardware = navigator.hardwareConcurrency || 1;
    const bsd = ["freebsd", "netbsd", "openbsd"].includes(asked);
    const diskGiB = Number(url.get("diskGiB"));
    const askedCpus = url.has("cpus")
        ? Math.floor(Number(url.get("cpus"))) || 1
        : asked === "freebsd" ? 1 : Math.max(1, Math.min(2, Math.floor(hardware / 2)));
    const cpus = Math.max(1, Math.min(maxSandboxCpus(worker, bsd), askedCpus));
    return {
        kernelUrl,
        kernelSmpUrl,
        linux,
        distro,
        distroWhy,
        layer,
        dev,
        runtime,
        // Existing links without a mode reopen their ArtifactFS mount.
        repositoryMode: url.get("repoMode") === "clone" ? "clone" : "mount",
        repository: (asked === "debian" || asked === "nixos") ? url.get("repo") : null,
        id: id && LINK_RE.test(id) ? id : null,
        jit: url.get("jit") !== "0",
        cpus,
        memMiB: memParam ?? (asked === "netbsd" ? 512 : asked === "openbsd" || asked === "freebsd" ? 1024 : auto.mib),
        memWhy: memParam ? `set to ${memParam} MiB` : auto.why,
        bsdDiskGiB: bsd && diskGiB > 0 && diskGiB <= MAX_DISK_GIB && Number.isInteger(diskGiB * 2) ? diskGiB : undefined,
        dataSizeGiB: integerResource(url.get("diskGiB"), 4, MAX_DISK_GIB) ?? 4,
        worker,
        wisp: [...__KW_WISP__],
        coarse,
        mobile,
    };
}
