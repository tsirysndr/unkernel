// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { smpKernelFromBundle } from "../../../../js/core/kpatch.ts";
import { readFileSync, writeFileSync, renameSync } from "node:fs";
const [source, destination] = process.argv.slice(2);
const bytes = readFileSync(source);
const smp = await smpKernelFromBundle(bytes) ?? bytes;
if (!WebAssembly.Module.imports(await WebAssembly.compile(smp)).some(i => i.name === "wasm_cpu_start"))
	throw new Error("This bundle contains only a uniprocessor kernel");
writeFileSync(destination + ".tmp", smp);
renameSync(destination + ".tmp", destination);
