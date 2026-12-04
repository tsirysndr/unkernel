// SPDX-License-Identifier: MIT
// Copyright (C) 2026 Tsiry Sandratraina
import { compile } from "tailwindcss";

const source = Bun.file(new URL("./src/welcome.css", import.meta.url));
const palette = Bun.file(new URL("./src/palette.css", import.meta.url));
const sheet = await compile((await palette.text()) + "\n" + (await source.text()));
await Bun.write(new URL("../crates/ssh-welcome/src/welcome.css", import.meta.url), sheet.build([]));
