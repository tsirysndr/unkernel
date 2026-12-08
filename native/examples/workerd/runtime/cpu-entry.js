// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { runCpu } from "../../../../js/core/cpu.ts";

globalThis.cpuStart = init => {
	// Bare V8 CPU threads have no workerd IoContext, so their Date.now() is zero.
	if (init.hostTime) Date.now = () => Number(Atomics.load(init.hostTime, 0));
	if (init.go) {
		while (!Atomics.load(init.go, 0)) Atomics.wait(init.go, 0, 0, 100);
		init.idle = new BigInt64Array(init.go.buffer)[1];
		delete init.go;
	}
	runCpu(init, { post: msg => cpuPost(JSON.stringify(msg, (key, value) => key === "bytes" ? Array.from(value) : value)) })
		.catch(error => cpuPost(JSON.stringify({ t: "trap", error: String(error) })));
};
