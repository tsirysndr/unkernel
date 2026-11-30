// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{
    fs,
    process::{Command, Stdio},
};

/// Exercise the public preparation and boot paths. The suspended calls share
/// RAM but have different entry points, arguments, and live Wasm locals.
#[test]
fn interleaved_kernel_stacks() {
    run(
        r#"(module
      (import "env" "memory" (memory 1))
      (import "unkernel" "wasm_switch_to" (func $switch (param i64 i64 i32 i32) (result i64)))
      (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
      (global (export "wasm_host_irqs") i32 (i32.const 0))
      (func $read (result i32) (i32.load (i32.const 32)))
      (func $check (param i32) (if (i32.eqz (local.get 0)) (then unreachable)))
      (func (export "_start") (local $saved i32)
        (i32.store (i32.const 32) (i32.const 41))
        (local.set $saved (call $read))
        (call $check (i64.eq (call $switch (i64.const 1) (i64.const 2) (i32.const 1) (i32.const 0)) (i64.const 2)))
        (call $check (i32.eq (local.get $saved) (i32.const 41)))
        (call $check (i32.eq (call $read) (i32.const 42)))
        (i32.store (i32.const 32) (i32.const 43))
        (drop (call $switch (i64.const 1) (i64.const 2) (i32.const 0) (i32.const 1))) unreachable)
      (func (export "ret_from_fork") (param $prev i64) (param $next i64) (local $saved i32)
        (call $check (i64.eq (local.get $prev) (i64.const 1)))
        (i32.store (i32.const 32) (i32.const 42))
        (local.set $saved (call $read))
        (call $check (i64.eq (call $switch (local.get $next) (local.get $prev) (i32.const 0) (i32.const 0)) (i64.const 1)))
        (call $check (i32.eq (local.get $saved) (i32.const 42)))
        (call $check (i32.eq (call $read) (i32.const 43)))
        (call $exit (i32.const 0)) unreachable))"#,
        1,
    );
}

fn run(wat: &str, cpus: u32) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("switch.wat");
    let output = dir.path().join("switch.wasm");
    fs::write(&input, wat).unwrap();
    let cli = env!("CARGO_BIN_EXE_unkernel-native");
    assert!(
        Command::new(cli)
            .arg("prepare")
            .arg(input)
            .arg("-o")
            .arg(&output)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new(cli)
            .arg("run")
            .arg(output)
            .args(["--mem", "4", "--cpus", &cpus.to_string()])
            .stdin(Stdio::null())
            .status()
            .unwrap()
            .success()
    );
}

/// A secondary must run while CPU 0 is blocked inside a Wasm atomic wait.
/// The result also checks shared RAM and distinct instance-local globals.
#[test]
fn concurrent_guest_cpus() {
    run(
        r#"(module
      (import "env" "memory" (memory 1 256 shared))
      (import "unkernel" "wasm_cpu_count" (func $count (result i32)))
      (import "unkernel" "wasm_cpu_start" (func $start (param i32 i64) (result i32)))
      (import "unkernel" "wasm_init_flag" (func $flag (result i64)))
      (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
      (global (export "wasm_host_irqs") i32 (i32.const 4))
      (global (export "__wasm_init_memory_flag") i32 (i32.const 8))
      (global $local (mut i32) (i32.const 0))
      (func (export "ret_from_fork") (param i64 i64) unreachable)
      (func (export "_start")
        (if (i32.ne (call $count) (i32.const 2)) (then unreachable))
        (i32.atomic.store (i32.const 8) (i32.const 2))
        (global.set $local (i32.const 99))
        (if (call $start (i32.const 1) (i64.const 123)) (then unreachable))
        (drop (memory.atomic.wait32 (i32.const 16) (i32.const 0) (i64.const 5000000000)))
        (if (i32.ne (i32.atomic.load (i32.const 16)) (i32.const 7)) (then unreachable))
        (call $exit (i32.const 0)))
      (func (export "kw_secondary_entry") (param $idle i64)
        (if (i64.ne (local.get $idle) (i64.const 123)) (then unreachable))
        (if (i64.ne (call $flag) (i64.const 8)) (then unreachable))
        (if (global.get $local) (then unreachable))
        (i32.atomic.store (i32.const 16) (i32.const 7))
        (drop (memory.atomic.notify (i32.const 16) (i32.const 1)))
        (loop $park (br $park))))"#,
        2,
    );
}
