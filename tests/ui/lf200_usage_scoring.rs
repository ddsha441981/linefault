// LF200 Usage-Aware False Sharing UI Test
//
// Tests the v0.3.0 MIR-based usage analysis with confidence scoring.
// Each struct exercises a different scoring path:
//   1. High-usage struct (loops + atomics) → LF200 VERY_HIGH
//   2. No-impl struct → LF200 (structural only, usage=0)
//   3. Low-contention struct → LF200 with minimal usage

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

// === Case 1: High usage — loops + atomics → VERY_HIGH ===
struct HotCounter {
    reads: AtomicU64,
    writes: AtomicU64,
}

impl HotCounter {
    fn hammer(&self, n: u64) {
        for _ in 0..n {
            self.reads.fetch_add(1, Ordering::Relaxed);
            self.writes.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// === Case 2: No impl methods — structural only ===
struct NoImplStruct {
    x: AtomicUsize,
    y: AtomicUsize,
}

// === Case 3: Single non-loop method ===
struct LightStruct {
    counter: AtomicU64,
    flag: AtomicU64,
}

impl LightStruct {
    fn bump(&self) {
        self.counter.fetch_add(1, Ordering::Relaxed);
    }
}

fn main() {}
