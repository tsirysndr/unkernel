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
    exports(&bytes, false)
}

/// Export mutable scalar globals for checkpoints. Modules that mutate tables or
/// passive segment lifetimes need additional state to be restorable.
pub fn checkpoint_module(bytes: &[u8]) -> Result<Vec<u8>> {
    exports(bytes, true)
}

fn exports(bytes: &[u8], checkpoint: bool) -> Result<Vec<u8>> {
    let mut globals = Vec::new();
    let mut module = Module::new();
    for payload in Parser::new(0).parse_all(&bytes) {
        let payload = payload?;
        if checkpoint {
            match &payload {
                Payload::GlobalSection(reader) => {
                    for (i, g) in reader.clone().into_iter().enumerate() {
                        let ty = g?.ty;
                        if ty.mutable {
                            ensure!(
                                matches!(
                                    ty.content_type,
                                    wasmparser::ValType::I32
                                        | wasmparser::ValType::I64
                                        | wasmparser::ValType::F32
                                        | wasmparser::ValType::F64
                                ),
                                "unsupported mutable global type for checkpoints"
                            );
                            globals.push(i as u32);
                        }
                    }
                }
                Payload::CodeSectionEntry(body) => {
                    use wasmparser::Operator::*;
                    for op in body.get_operators_reader()? {
                        ensure!(
                            !matches!(
                                op?,
                                TableSet { .. }
                                    | TableFill { .. }
                                    | TableCopy { .. }
                                    | TableGrow { .. }
                                    | TableInit { .. }
                                    | ElemDrop { .. }
                                    | DataDrop { .. }
                            ),
                            "kernel uses mutable table or passive segment state unsupported by checkpoints"
                        );
                    }
                }
                _ => {}
            }
        }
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
            if checkpoint {
                for i in &globals {
                    section.export(&format!("kw_checkpoint_global_{i}"), ExportKind::Global, *i);
                }
            } else {
                section.export(STACK_MEMORY, ExportKind::Memory, 1);
            }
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
