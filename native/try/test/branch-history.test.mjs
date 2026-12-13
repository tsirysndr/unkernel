// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import assert from "node:assert/strict";
import { test } from "node:test";
import { deletedBranch, family, markDeletion, recordBranch } from "../src/branches/branch-history.ts";

test("deleting an ancestor preserves existing and concurrently registered children", () => {
	globalThis.window = new EventTarget();
	globalThis.location = new URL("https://example.org/try/");
	Object.defineProperty(globalThis, "localStorage", { configurable: true, value: {
		getItem(key) { return this[key] ?? null; },
		setItem(key, value) { this[key] = value; },
	} });
	const root = { id: "root", name: "root", link: "a".repeat(32), created: 1 };
	const branch = { id: "branch", name: "branch", parent: root.id, link: "b".repeat(32), created: 2 };
	recordBranch(root);
	recordBranch(branch);
	recordBranch({ id: "child", name: "child", parent: branch.id, created: 3 });
	assert.throws(() => markDeletion(root, "pending"));
	markDeletion(branch, "pending");
	markDeletion(branch, "done");
	recordBranch(branch);
	recordBranch({ id: "late", name: "late", parent: branch.id, created: 4 });
	assert.deepEqual(family("late").map(n => [n.id, n.parent]), [
		["root", undefined], ["child", "root"], ["late", "root"],
	]);
	assert.equal(deletedBranch(branch.link).deletion, "done");
});
