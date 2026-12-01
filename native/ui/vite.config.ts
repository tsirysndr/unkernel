// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { defineConfig } from "vite";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [tailwindcss()],
  build: {
    outDir: "bundle",
    license: { fileName: "licenses.md" },
    rolldownOptions: {
      output: {
        codeSplitting: false,
        entryFileNames: "ui/app.js",
        assetFileNames: "ui/[name][extname]",
      },
    },
  },
});
