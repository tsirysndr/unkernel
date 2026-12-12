// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export const make = value => ({ value });
export const get = ref => ref.value;
export const set = (ref, value) => { ref.value = value; };
