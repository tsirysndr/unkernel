// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { Result$Ok, Result$Error } from "../gleam.mjs";
import { Option$Some, Option$None } from "../../gleam_stdlib/gleam/option.mjs";

const option = value => value === null || value === undefined ? Option$None() : Option$Some(value);
function attempt(work) {
	try {
		work();
		return Result$Ok(undefined);
	} catch (error) {
		return Result$Error(String(error?.message));
	}
}

export const container = state => state.container;
export const running = container => container.running;
export const image = (container, name) => option(container.images[name]);
export const start = (container, options) => attempt(() => container.start(options));
export const destroy = container => container.destroy();
export const snapshot = (container, name) => container.snapshotContainer({ name }).then(s => [s.id, s.size]);
export const set_inactivity_timeout = (container, ms) => container.setInactivityTimeout(ms);
export const intercept_outbound_http = (container, address, binding) => container.interceptOutboundHttp(address, binding);
export const exec = (container, command, options) => container.exec(command.toArray(), options);
export const stdin = process => option(process.stdin);
export const stdout = process => option(process.stdout);
export const stderr = process => option(process.stderr);
export const exit_code = process => process.exitCode;
export const on_exit = (process, done) => { process.exitCode.then(() => done(), () => done()); };
export const output = process => process.output().then(({ exitCode, stdout }) => [exitCode, new Uint8Array(stdout)]);
export const kill = (process, signal) => attempt(() => process.kill(signal));
export const resize = (process, cols, rows) => attempt(() => process.resize(cols, rows));
