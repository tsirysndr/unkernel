// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { services } from "./catalog.ts";

const frame = (window.frameElement as HTMLIFrameElement | null)?.dataset;
export const tabService = services.find(service => service.name === frame?.serviceName);
let finish: (() => void) | undefined;

// Print first-start output before handing the primary terminal to login.
// Service readiness uses the guest command channel independently of the shell.
export const initialServiceStart = tabService && frame?.startPending
    ? new Promise<void>(resolve => { finish = resolve; })
    : Promise.resolve();

export function finishServiceStart() {
    finish?.();
    finish = undefined;
}
