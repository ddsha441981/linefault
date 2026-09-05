// v0.6.4 (F-A) regression test: enum variant usage isolation
//
// Before the fix, `field_stats` was keyed by plain `usize` — shared across all
// variants. Variant B's cold fields would inherit Variant A's hot usage counts,
// producing a false LF200. After the fix, each variant's stats are isolated
// by (Option<u32>, usize) key.
//
// This enum has:
//   - Hot variant: 2 fields hammered in a loop → LF200 expected
//   - Cold variant: 2 fields never accessed → LF201 expected (zero usage)

use std::sync::atomic::{AtomicU64, Ordering};

enum CacheShard {
    Hot {
        counter_a: AtomicU64,
        counter_b: AtomicU64,
    },
    Cold {
        stale_a: AtomicU64,
        stale_b: AtomicU64,
    },
}

impl CacheShard {
    fn process(&self) {
        match self {
            CacheShard::Hot { counter_a, counter_b } => {
                for _ in 0..100 {
                    counter_a.fetch_add(1, Ordering::Relaxed);
                    counter_b.fetch_add(1, Ordering::Relaxed);
                }
            }
            CacheShard::Cold { .. } => {
                // Never accessed — these fields should get usage=0 → LF201
            }
        }
    }
}

fn main() {}
