// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use anyhow::{Context, Result, ensure};
use std::{fs, path::Path, process::Command};
use wasm_encoder::{ExportKind, ExportSection, Module, RawSection};
use wasmparser::{Parser, Payload};

mod safepoints;
pub use safepoints::MARKER as CHECKPOINT_COUNTER;
pub fn prepare_smp(path: &Path) -> Result<Vec<u8>> {
    let raw = tempfile::NamedTempFile::new()?;
    fs::write(raw.path(), safepoints::instrument(&fs::read(path)?)?)?;
    let prepared = prepare(raw.path())?;
    if !needs_local_compaction(&prepared)? {
        return Ok(prepared);
    }

    // Asyncify flattens large suspendable functions. Fold temporary assignments
    // before removing the now-unused locals from their declarations.
    fs::write(raw.path(), &prepared)?;
    let compact = tempfile::NamedTempFile::new()?;
    let status = Command::new("wasm-opt")
        .arg(raw.path())
        .args([
            "--all-features",
            "--disable-compact-imports",
            "-g",
            "--simplify-locals",
            "--reorder-locals",
            "-o",
        ])
        .arg(compact.path())
        .status()
        .context("compact checkpoint locals with Binaryen")?;
    ensure!(
        status.success(),
        "checkpoint local compaction failed ({status})"
    );
    let bytes = fs::read(compact.path())?;
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&bytes)
        .context("validate compacted checkpoint module")?;
    Ok(bytes)
}

fn needs_local_compaction(bytes: &[u8]) -> Result<bool> {
    // Wasmtime counts parameters in its 50,000-local limit. Leave room for
    // the maximum 1,000 function parameters when inspecting body declarations.
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = payload? {
            let mut count = 0u32;
            for group in body.get_locals_reader()? {
                count = count.saturating_add(group?.0);
                if count > 49_000 {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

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
    exports(&bytes, false, false)
}

/// Export mutable scalar globals for checkpoints. Modules that mutate tables or
/// passive segment lifetimes need additional state to be restorable.
pub fn checkpoint_module(bytes: &[u8]) -> Result<Vec<u8>> {
    exports(bytes, true, false)
}

pub fn smp_checkpoint_module(bytes: &[u8]) -> Result<Vec<u8>> {
    // Each SMP instance has executed its start function before we save or
    // restore its globals, including the linker's one-time data segment drops.
    exports(bytes, true, true)
}

fn exports(bytes: &[u8], checkpoint: bool, shared_initializer: bool) -> Result<Vec<u8>> {
    let mut globals = Vec::new();
    let mut imported_funcs = 0;
    let mut start = None;
    let mut body_index = 0;
    let mut module = Module::new();
    for payload in Parser::new(0).parse_all(&bytes) {
        let payload = payload?;
        if checkpoint {
            match &payload {
                Payload::ImportSection(r) => {
                    for imp in r.clone().into_imports() {
                        if matches!(imp?.ty, wasmparser::TypeRef::Func(_)) {
                            imported_funcs += 1;
                        }
                    }
                }
                Payload::StartSection { func, .. } => start = Some(*func),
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
                    let initializer =
                        shared_initializer && Some(imported_funcs + body_index) == start;
                    body_index += 1;
                    for op in body.get_operators_reader()? {
                        let op = op?;
                        ensure!(
                            !matches!(
                                op,
                                TableSet { .. }
                                    | TableFill { .. }
                                    | TableCopy { .. }
                                    | TableGrow { .. }
                                    | TableInit { .. }
                                    | ElemDrop { .. }
                            ) && (initializer || !matches!(op, DataDrop { .. })),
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
