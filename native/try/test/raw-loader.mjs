// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Node loader for the tests: `x.sh?raw` imports (Vite's) become the file's text.
import { readFile } from "node:fs/promises";
export async function resolve(specifier, context, next) {
	if (specifier.endsWith("?raw")) {
		const r = await next(specifier.slice(0, -4), context);
		return { ...r, url: `${r.url}?raw`, shortCircuit: true };
	}
	return next(specifier, context);
}
export async function load(url, context, next) {
	if (url.endsWith("?raw")) {
		const text = await readFile(new URL(url.slice(0, -4)), "utf8");
		return { format: "module", source: `export default ${JSON.stringify(text)};`, shortCircuit: true };
	}
	return next(url, context);
}
