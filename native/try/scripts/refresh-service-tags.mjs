// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Refresh the browser's offline catalog from the public container registries.
import { writeFile } from "node:fs/promises";
import { services } from "../src/services/catalog.ts";

const limit = 100;
const order = new Intl.Collator("en", { numeric: true });
const version = /^(?:latest|v?\d[\w.-]{0,100})$/;
const stable = tag => !/nightly|snapshot|[-.]dev|alpha|beta|(?:[.-]|\d)rc\d*|preview/i.test(tag);
const compare = (a, b) => Number(stable(b)) - Number(stable(a)) || order.compare(b, a);
const arm64 = image => image.os === "linux" && image.architecture === "arm64";
async function json(url, headers) {
    for (let attempt = 0; ; attempt++) {
        const response = await fetch(url, { headers, signal: AbortSignal.timeout(30000) });
        if (response.ok) return response.json();
        if (attempt === 2 || (response.status !== 429 && response.status < 500))
            throw new Error(url + " returned " + response.status);
        await new Promise(resolve => setTimeout(resolve, 3000 * (attempt + 1)));
    }
}
async function dockerHub(image) {
    const repo = image.includes("/") ? image : "library/" + image;
    const tags = new Set();
    for (let page = 1; page <= 6; page++) {
        const data = await json("https://hub.docker.com/v2/repositories/" + repo + "/tags?page_size=100&page=" + page);
        for (const tag of data.results) {
            if (version.test(tag.name) && !/(?:^|-)builder(?:-|$)/.test(tag.name) && tag.images?.some(arm64)) tags.add(tag.name);
        }
        if (!data.next || [...tags].filter(stable).length >= limit) break;
    }
    return [...tags].sort(compare).slice(0, limit);
}
async function ghcr(image) {
    const repo = image.slice("ghcr.io/".length);
    const { token } = await json("https://ghcr.io/token?service=ghcr.io&scope=repository:" + repo + ":pull");
    const headers = { Authorization: "Bearer " + token, Accept: "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json" };
    const base = "https://ghcr.io/v2/" + repo;
    const { tags } = await json(base + "/tags/list?n=10000", headers);
    const candidates = tags.filter(tag => /^v?\d+\.\d+\.\d+$/.test(tag)).sort(order.compare).reverse();
    const result = [];
    for (let i = 0; i < Math.min(candidates.length, limit); i += 4) {
        const batch = candidates.slice(i, i + 4);
        const indices = await Promise.all(batch.map(tag => json(base + "/manifests/" + tag, headers)));
        result.push(...batch.filter((_, n) => indices[n].manifests?.some(m => m.platform && arm64(m.platform))));
    }
    return result;
}
const catalog = {};
for (const { image, server } of services) {
    if (server || image === "prisma" || image.startsWith("quay.io/")) continue;
    const tags = image.startsWith("ghcr.io/") ? await ghcr(image) : await dockerHub(image);
    catalog[image] = tags.sort(compare);
    console.log(image, tags.length);
}
await writeFile(new URL("../src/services/image-tags.json", import.meta.url), JSON.stringify(catalog, null, 2) + "\n");
