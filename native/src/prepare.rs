// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, ensure};
use std::{fs, path::Path, process::Command};
use wasm_encoder::{ExportKind, ExportSection, Module, RawSection};
use wasmparser::{Parser, Payload};

pub const STACK_MEMORY: &str = "unkernel_asyncify_memory";

/// Binaryen creates a private second memory for the unwind buffer. Export it
/// to the scheduler so parked stacks never alias the kernel's physical RAM.
pub fn prepare(path: &Path) -> Result<Vec<u8>> {
    let output = tempfile::NamedTempFile::new()?;
    let status = Command::new("wasm-opt")
        .arg(path)
        .args([
            "--all-features",
            "--disable-compact-imports",
            "--strip-dwarf",
            "-g",
            "--asyncify",
            "--pass-arg=asyncify-imports@unkernel.wasm_switch_to",
            "--pass-arg=asyncify-in-secondary-memory",
            "--pass-arg=asyncify-secondary-memory-size@16",
            // Asyncify can flatten legacy try/catch before it becomes try_table.
            "--translate-to-exnref",
            "-o",
        ])
        .arg(output.path())
        .status()
        .context("run Binaryen wasm-opt")?;
    ensure!(status.success(), "wasm-opt failed ({status})");
    let bytes = fs::read(output.path())?;
    let mut module = Module::new();
    for payload in Parser::new(0).parse_all(&bytes) {
        let payload = payload?;
        if let Payload::ExportSection(exports) = payload {
            let mut section = ExportSection::new();
            for export in exports {
                let e = export?;
                let kind = match e.kind {
                    wasmparser::ExternalKind::Func => ExportKind::Func,
                    wasmparser::ExternalKind::Global => ExportKind::Global,
                    wasmparser::ExternalKind::Memory => ExportKind::Memory,
                    wasmparser::ExternalKind::Table => ExportKind::Table,
                    wasmparser::ExternalKind::Tag => ExportKind::Tag,
                    _ => anyhow::bail!("unsupported export {}", e.name),
                };
                section.export(e.name, kind, e.index);
            }
            section.export(STACK_MEMORY, ExportKind::Memory, 1);
            module.section(&section);
        } else if let Some((id, range)) = payload.as_section() {
            module.section(&RawSection {
                id,
                data: &bytes[usize::try_from(range.start)?..usize::try_from(range.end)?],
            });
        }
    }
    Ok(module.finish())
}
