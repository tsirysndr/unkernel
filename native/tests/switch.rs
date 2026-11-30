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
    run_with_args(wat, cpus, &[]);
}

fn run_with_args(wat: &str, cpus: u32, args: &[&str]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("switch.wat");
    let output = dir.path().join("switch.wasm");
    fs::write(&input, wat).unwrap();
    let cli = env!("CARGO_BIN_EXE_unkernel");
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
    let result = Command::new(cli)
        .arg("run")
        .arg(output)
        .args(["--mem", "4", "--cpus", &cpus.to_string()])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(result.status.success(), "{stderr}");
    stderr.into_owned()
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

/// The same slot can be recompiled before kwemu frees it. A failed install
/// must leave the current function callable, and free must recover the stub.
#[test]
fn guest_jit_slot_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("region.wat");
    let output = dir.path().join("region.wasm");
    fs::write(
        &input,
        r#"(module
      (import "env" "memory" (memory 1))
      (import "env" "table" (table 2 funcref))
      (func (export "f") (param i64 i64 i64 i64) (result i64)
        (i64.load (i32.const 256))))"#,
    )
    .unwrap();
    assert!(
        Command::new("wasm-opt")
            .arg(&input)
            .arg("-o")
            .arg(&output)
            .status()
            .unwrap()
            .success()
    );
    let bytes = fs::read(output).unwrap();
    let data = bytes
        .iter()
        .map(|b| format!("\\{b:02x}"))
        .collect::<String>();
    let kernel = format!(
        r#"(module
      (type $region (func (param i64 i64 i64 i64) (result i64)))
      (import "env" "memory" (memory 1))
      (import "unkernel" "kw_host_jit_caps" (func $caps (result i32)))
      (import "unkernel" "kw_host_jit_compile" (func $compile (param i64 i64 i32 i32) (result i32)))
      (import "unkernel" "kw_host_jit_free" (func $free (param i32)))
      (import "wasi_snapshot_preview1" "proc_exit" (func $exit (param i32)))
      (global (export "wasm_host_irqs") i32 (i32.const 0))
      (table (export "__indirect_function_table") 2 funcref)
      (elem (i32.const 1) $stub)
      (func (export "kw_debug_cpu_of_jit_buf") (param $buf i64) (result i64)
        (if (i64.ne (local.get $buf) (i64.const 512)) (then unreachable))
        (i64.const 128))
      (func (export "kw_debug_stats") (param $cpu i64) (param $out i64)
        (if (i64.ne (local.get $cpu) (i64.const 128)) (then unreachable))
        (i64.store offset=32 (i32.wrap_i64 (local.get $cpu)) (i64.const 200))
        (i64.store offset=1624 (i32.wrap_i64 (local.get $out)) (i64.const 120))
        (i64.store offset=1632 (i32.wrap_i64 (local.get $out)) (i64.const 2))
        (i64.store offset=3496 (i32.wrap_i64 (local.get $out)) (i64.const 13))
        (i64.store offset=3512 (i32.wrap_i64 (local.get $out)) (i64.const 3))
        (i64.store offset=3520 (i32.wrap_i64 (local.get $out)) (i64.const 4))
        (i64.store offset=3528 (i32.wrap_i64 (local.get $out)) (i64.const 1))
        (i64.store offset=3688 (i32.wrap_i64 (local.get $out)) (i64.const 3)))
      (data (i32.const 512) "{data}")
      (func $stub (type $region) (param i64 i64 i64 i64) (result i64) (i64.const 7))
      (func $check (param i32) (if (i32.eqz (local.get 0)) (then unreachable)))
      (func $call (result i64) (call_indirect (type $region)
         (i64.const 0) (i64.const 0) (i64.const 0) (i64.const 0) (i32.const 1)))
      (func $install (param i64) (result i32)
         (call $compile (local.get 0) (i64.const {len}) (i32.const 1) (i32.const 0)))
      (func (export "ret_from_fork") (param i64 i64) unreachable)
      (func (export "_start")
         (call $check (i32.eq (call $caps) (i32.const 51)))
         (i64.store (i32.const 256) (i64.const 42))
         (call $check (i32.eqz (call $install (i64.const 512))))
         (call $check (i64.eq (call $call) (i64.const 42)))
         (call $check (i32.eqz (call $install (i64.const 512))))
         (call $check (i32.lt_s (call $install (i64.const 0)) (i32.const 0)))
         (call $check (i64.eq (call $call) (i64.const 42)))
         (call $free (i32.const 1))
         (call $check (i64.eq (call $call) (i64.const 7)))
         (call $exit (i32.const 0))))"#,
        len = bytes.len()
    );
    let report = run_with_args(&kernel, 1, &["--jit", "--stats"]);
    assert!(
        report.contains(
            "[jit cpu0] enabled installed=2 reused=1 failed=1 freed=1 live=0 peak_live=1"
        ),
        "{report}"
    );
    assert!(report.contains("[kwemu cpu0] retired=200 compiled=120 share=60.00% handbacks=2 entries=13 side=3 direct=4 indirect=1 stops=3"), "{report}");
}
