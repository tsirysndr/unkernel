// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

export function workerdClock() {
	const time = new BigInt64Array(new SharedArrayBuffer(8));
	let previous = 0;
	function now() {
		// workerd's performance.now() is Unix epoch time in whole milliseconds.
		const ms = performance.now();
		if (ms > previous) {
			Atomics.store(time, 0, BigInt(ms));
			previous = ms;
		}
		return previous;
	}
	now();
	return { time, now };
}

// The opt-in binding runs each secondary in its own isolate and OS thread.
export function spawnCpu(binding, init, clock) {
	init.hostTime = clock.time;
	const poll = binding.startSandboxCpu(init);
	let timer;
	return {
		listen(listener) {
			timer = setInterval(() => {
				try {
					// Advance the shared clock even when CPU 0 is idle.
					if (init.cpu === 1) clock.now();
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
