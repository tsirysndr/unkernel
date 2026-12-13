// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The Try Sandbox page: a plain static Vite build (dist/, base /try/), React
// for the bar, the SDK from ../../js/core. Build-time inputs are environment
// variables (scripts/kernel.ts): KW_KERNEL, KW_DISTROS + KW_DISTROS_URL,
// KW_TRY_ORIGIN, KW_TRY_DEBIAN_SHA256, KW_WISP. The dev server sends the
// cross-origin isolation headers the production server (Caddy) must send
// too: COOP same-origin and COEP require-corp (README.md).
import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { tryDefines, tryKernelPlugin } from "./scripts/kernel.ts";

const ISOLATION = { "cross-origin-opener-policy": "same-origin", "cross-origin-embedder-policy": "require-corp" };

export default defineConfig({
	base: "/try/",
	resolve: { dedupe: ["react", "react-dom"] },
	// The SDK is imported from source outside this directory.
	server: { port: 8081, headers: ISOLATION, fs: { allow: [path.resolve(import.meta.dirname, "../..")] } },
	preview: { headers: ISOLATION },
	build: { target: "esnext", outDir: "dist", emptyOutDir: true },
	// The SDK's kernel worker (js/web/worker.ts): a module worker Vite bundles.
	worker: { format: "es" },
	define: tryDefines(),
	plugins: [tryKernelPlugin(), react(), tailwindcss()],
});
