// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

// The opt-in native binding owns a V8 isolate on an OS thread. Only the
// compiled module and the buffers for this kernel are shared with it.
export function spawnCpu(binding, init) {
	const poll = binding.startSandboxCpu(init);
	let timer;
	return {
		listen(listener) {
			timer = setInterval(() => {
				try {
					for (const json of poll(false)) {
						const message = JSON.parse(json);
						if (message.bytes) message.bytes = Uint8Array.from(message.bytes);
						listener.message(message);
					}
				} catch (error) {
					clearInterval(timer);
					listener.error(error);
				}
			}, 10);
		},
		terminate() { clearInterval(timer); poll(true); }
	};
}
