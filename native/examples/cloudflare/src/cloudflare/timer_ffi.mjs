// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

export async function race_timeout(work, ms, fallback) {
	let timer;
	const timeout = new Promise(resolve => { timer = setTimeout(resolve, ms, fallback); });
	try {
		return await Promise.race([work, timeout]);
	} finally {
		clearTimeout(timer);
	}
}
