// SPDX-License-Identifier: MIT
// Copyright (C) 2026 unkernel contributors
import { createKernel } from "unkernel/node";

export const options = () => ({});
export const withMemory = (opts, memoryMiB) => ({ ...opts, memoryMiB });
export const withDistro = (opts, distro) => ({ ...opts, distro });
export const boot = createKernel;
export const stop = async (vm) => { await vm.stop(); };

export async function withKernel(opts, run) {
	const vm = await boot(opts);
	try {
		return await run(vm);
	} finally {
		await stop(vm);
	}
}

export async function exec(args, vm, file, exited, signaled, result) {
	const { stdout, stderr, exitCode, signal } = await vm.exec(file, args);
	return result(stdout, stderr, signal === null ? exited(exitCode) : signaled(signal));
}
