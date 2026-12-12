// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
// Registers the loader that turns Vite's `x.sh?raw` imports into the file's text, so Node runs the sources.
import { register } from "node:module";
register("./raw-loader.mjs", import.meta.url);
