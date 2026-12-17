// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina

import assert from "node:assert/strict";
import test from "node:test";
import { publishMonotonicNs } from "../js/core/wasi.ts";

test("SMP clock holds its last reading across skewed CPU samples", () => {
	const owner = new BigInt64Array(new SharedArrayBuffer(8));
	const secondary = structuredClone(owner);
	assert.equal(publishMonotonicNs(owner, 28399400000n), 28399400000n);
	assert.equal(publishMonotonicNs(secondary, 28396160234n), 28399400000n);
	assert.equal(publishMonotonicNs(secondary, 28399400001n), 28399400001n);
	assert.equal(publishMonotonicNs(owner, 28399400000n), 28399400001n);
});
