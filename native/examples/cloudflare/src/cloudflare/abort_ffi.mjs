// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
export const controller = () => new AbortController();
export const signal = controller => controller.signal;
export const abort = controller => { controller.abort(); };
