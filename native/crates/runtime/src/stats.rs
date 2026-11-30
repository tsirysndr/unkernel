// SPDX-License-Identifier: GPL-2.0-or-later
// Copyright (C) 2026 Tsiry Sandratraina

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};

/// Host-side counters for one guest CPU. An installation can reuse code
/// already compiled in this CPU's Wasmtime store.
#[derive(Clone, Copy, Debug, Default)]
pub struct JitCounters {
    pub requested: bool,
    pub installed: u64,
    pub reused: u64,
    pub failed: u64,
    pub freed: u64,
    pub live: usize,
    pub peak_live: usize,
    pub install_time: Duration,
}

/// A live report, including counters from workers still running at shutdown.
#[derive(Clone, Default)]
pub struct JitStats(Arc<Mutex<BTreeMap<i32, JitCounters>>>);

impl JitStats {
    pub(crate) fn update(&self, cpu: i32, f: impl FnOnce(&mut JitCounters)) {
        f(self.0.lock().unwrap().entry(cpu).or_default());
    }

    pub fn snapshot(&self) -> BTreeMap<i32, JitCounters> {
        self.0.lock().unwrap().clone()
    }
}
