// LF200 Multi-Variant Enum UI Test (v0.4.6 I2 regression coverage)
//
// Before v0.4.6, `risky_structs` was keyed by DefId with a scalar value, so an
// enum with several risky variants only kept the LAST one (each insert overwrote
// the previous). After the `HashMap<DefId, Vec<StructRiskInfo>>` refactor every
// risky variant must surface its own LF200/LF201 diagnostic.
//
// This enum has TWO risky variants, each with >= 2 co-located atomics that are
// actually hammered in a loop, so both must appear in the blessed .stderr.

use std::sync::atomic::{AtomicU64, Ordering};

enum Shard {
    // Variant 1: two hot atomics.
    Counters {
        reads: AtomicU64,
        writes: AtomicU64,
    },
    // Variant 2: two more hot atomics — must ALSO be flagged, not overwritten.
    Metrics {
        hits: AtomicU64,
        misses: AtomicU64,
    },
}

impl Shard {
    fn hammer(&self, n: u64) {
        match self {
            Shard::Counters { reads, writes } => {
                for _ in 0..n {
                    reads.fetch_add(1, Ordering::Relaxed);
                    writes.fetch_add(1, Ordering::Relaxed);
                }
            }
            Shard::Metrics { hits, misses } => {
                for _ in 0..n {
                    hits.fetch_add(1, Ordering::Relaxed);
                    misses.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
    }
}

fn main() {}
