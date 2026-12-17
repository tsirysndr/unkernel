// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Build-time constants (vite.config.ts `define`, scripts/kernel.ts).

/** KW_TRY_ORIGIN: the SSH gateway's origin (registration.ts); "" for the page's own origin. */
declare const __KW_TRY_ORIGIN__: string;
/** KW_WISP, split at commas: the Wisp servers the guest's network uses (default ["/wisp/"], on the page's origin). */
declare const __KW_PROFILE_INIT__: string;
declare const __KW_REPO_LAYER__: string;
declare const __KW_WISP__: readonly string[];

/** The page's kernel and images (scripts/kernel.ts tryKernelPlugin()). */
declare module "virtual:try-kernel" {
    export const kernelUrl: URL;
    export const kernelSmpUrl: URL | null;
    export const distros: {
        name: string;
        url: string;
        size: number;
        sha256: string;
        segmented?: boolean;
        imageId?: string;
    }[];
    export const linux: string;
    export const kernelSha256: string;
}
