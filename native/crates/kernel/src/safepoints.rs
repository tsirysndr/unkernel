// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina
use anyhow::{Context, Result, ensure};
use wasm_encoder::{CodeSection, Encode, Instruction as I, Module, RawSection};
use wasmparser::{Operator, Parser, Payload, TypeRef};

pub const MARKER: &str = "unkernel_checkpoint_counter";

// Reuse the suspendable switch import with a reserved, impossible task switch.
// Sample loops to bound rendezvous latency even when a vCPU is spinning on a
// guest lock. Check before sleeping so idle CPUs participate as well.
pub fn instrument(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut out = Module::new();
    let mut code = CodeSection::new();
    let mut shared_memory = false;
    let mut switch = None;
    let mut poll = None;
    let mut funcs = 0;
    let mut global = 0;
    let mut start = None;
    let mut bodies = 0;
    let mut probe = vec![];
    for event in Parser::new(0).parse_all(bytes) {
        let event = event?;
        match &event {
            Payload::ImportSection(r) => {
                for imp in r.clone().into_imports() {
                    let imp = imp?;
                    match imp.ty {
                        TypeRef::Func(_) => {
                            if imp.name == "wasm_switch_to" {
                                switch = Some(funcs);
                            }
                            if imp.name == "poll_oneoff" {
                                poll = Some(funcs);
                            }
                            funcs += 1;
                        }
                        TypeRef::Memory(ty) => shared_memory |= ty.shared,
                        TypeRef::Global(_) => {
                            anyhow::bail!("imported globals unsupported in checkpoint kernels")
                        }
                        _ => {}
                    }
                }
            }
            Payload::StartSection { func, .. } => start = Some(*func),
            Payload::GlobalSection(r) => {
                global = r.count();
                let mut v = vec![];
                (global + 1).encode(&mut v);
                v.extend_from_slice(&bytes[r.original_position() as usize..r.range().end as usize]);
                wasm_encoder::GlobalType {
                    val_type: wasm_encoder::ValType::I32,
                    mutable: true,
                    shared: false,
                }
                .encode(&mut v);
                wasm_encoder::ConstExpr::i32_const(0).encode(&mut v);
                out.section(&RawSection { id: 6, data: &v });
                continue;
            }
            Payload::ExportSection(r) => {
                let mut v = vec![];
                (r.count() + 1).encode(&mut v);
                v.extend_from_slice(&bytes[r.original_position() as usize..r.range().end as usize]);
                MARKER.encode(&mut v);
                v.push(3);
                global.encode(&mut v);
                out.section(&RawSection { id: 7, data: &v });
                continue;
            }
            Payload::CodeSectionStart { .. } => {
                for op in [
                    I::I64Const(0),
                    I::I64Const(0),
                    I::I32Const(-1),
                    I::I32Const(-1),
                    I::Call(switch.context("missing task switch")?),
                    I::Drop,
                ] {
                    op.encode(&mut probe);
                }
                continue;
            }
            Payload::CodeSectionEntry(body) => {
                let mut ops = body.get_operators_reader()?;
                let mut pos = body.range().start as usize;
                let mut buf = Vec::new();
                let instrument = Some(funcs + bodies) != start;
                while !ops.eof() {
                    let at = ops.original_position() as usize;
                    let op = ops.read()?;
                    let end = ops.original_position() as usize;
                    let wait = matches!(
                        op,
                        Operator::MemoryAtomicWait32 { .. } | Operator::MemoryAtomicWait64 { .. }
                    ) || matches!(op,Operator::Call{function_index} if Some(function_index)==poll);
                    if instrument && wait {
                        buf.extend(&bytes[pos..at]);
                        buf.extend(&probe);
                        pos = at;
                    }
                    if instrument && matches!(op, Operator::Loop { .. }) {
                        buf.extend(&bytes[pos..end]);
                        pos = end;
                        for op in [
                            I::GlobalGet(global),
                            I::I32Const(1),
                            I::I32Add,
                            I::GlobalSet(global),
                            I::GlobalGet(global),
                            I::I32Const(4095),
                            I::I32And,
                            I::I32Eqz,
                            I::If(wasm_encoder::BlockType::Empty),
                        ] {
                            op.encode(&mut buf);
                        }
                        buf.extend(&probe);
                        I::End.encode(&mut buf);
                    }
                }
                buf.extend(&bytes[pos..body.range().end as usize]);
                code.raw(&buf);
                bodies += 1;
                continue;
            }
            _ => {}
        }
        if !code.is_empty() {
            out.section(&code);
            code = CodeSection::new();
        }
        if let Some((id, range)) = event.as_section() {
            out.section(&RawSection {
                id,
                data: &bytes[range.start as usize..range.end as usize],
            });
        }
    }
    ensure!(
        shared_memory,
        "SMP checkpoints require a shared-memory module"
    );
    ensure!(switch.is_some(), "missing task switch");
    Ok(out.finish())
}
