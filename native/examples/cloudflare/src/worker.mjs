// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// The Worker's entry: the Gleam modules (src/unkernel_sandbox, built by
// `gleam build` into build/dev/javascript) behind the classes and handler the
// platform expects. Every method delegates to unkernel_sandbox/entry.gleam.
import { DurableObject } from "cloudflare:workers";
// The guest monitor's sampling script, shared with the native worker (a Text
// module: wrangler.jsonc rules).
import monitor from "../../../crates/api/src/monitor.sh";
import * as entry from "../build/dev/javascript/unkernel_sandbox/unkernel_sandbox/entry.mjs";

export { DirectoryBackupGateway } from "@cloudflare/sandbox";

export default {
	fetch(request, env) {
		return entry.worker_fetch(request, env);
	}
};

export class Registry extends DurableObject {
	constructor(ctx, env) {
		super(ctx, env);
		this.registry = entry.registry_new(ctx, env);
	}
	fetch(request) {
		return entry.registry_fetch(this.registry, request);
	}
}

export class Sandbox extends DurableObject {
	constructor(ctx, env) {
		super(ctx, env);
		this.sandbox = entry.sandbox_new(ctx, env, monitor);
		// A running container outlives the instance that set its timeout.
		ctx.blockConcurrencyWhile(() => entry.sandbox_resume(this.sandbox));
	}
	claim(seconds, image, identity) {
		return entry.sandbox_claim(this.sandbox, seconds, image, identity);
	}
	status(detail) {
		return entry.sandbox_status(this.sandbox, detail);
	}
	stop(purge, idle) {
		return entry.sandbox_stop(this.sandbox, purge, idle);
	}
	fetch(request) {
		return entry.sandbox_fetch(this.sandbox, request);
	}
	alarm() {
		return entry.sandbox_alarm(this.sandbox);
	}
}
