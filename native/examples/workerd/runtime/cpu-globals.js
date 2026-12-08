// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// A secondary isolate runs only the trusted CPU host. CPU 0 owns all devices.
const timers = [];
globalThis.setImmediate = fn => timers.push(fn);
globalThis.cpuTick = () => timers.shift()?.();
globalThis.queueMicrotask = fn => Promise.resolve().then(fn);
globalThis.performance = { timeOrigin: 0, now: () => Date.now() };
globalThis.crypto = { getRandomValues(view) { cpuRandom(view); return view; } };
globalThis.TextEncoder = class { encode(value) { return cpuEncode(String(value)); } };
globalThis.TextDecoder = class { decode(value) { return cpuDecode(value || new Uint8Array()); } };

// The module was compiled by workerd. Instantiate synchronously on this
// thread, then let runCpu drive JSPI continuations through microtasks.
WebAssembly.instantiate = (module, imports) => Promise.resolve(new WebAssembly.Instance(module, imports));
