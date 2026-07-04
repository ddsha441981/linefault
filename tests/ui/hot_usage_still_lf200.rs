// v0.6.2 guard — the usage-gate must NOT suppress genuinely-hot clusters. Same two-atomic
// shape as `zero_usage_structural.rs`, but here a hot loop hammers both fields → usage_score
// > 0 → LF200 still fires (usage-gated, as intended). This proves D3 gates on usage rather
// than blanket-demoting every co-located atomic pair.
//
// Expect: LF200 [VERY_HIGH] with a non-zero usage/access count.

use std::sync::atomic::{AtomicU64, Ordering};

struct HotPair {
    reads: AtomicU64,
    writes: AtomicU64,
}

impl HotPair {
    fn hammer(&self, n: u64) {
        for _ in 0..n {
            self.reads.fetch_add(1, Ordering::Relaxed);
            self.writes.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn main() {
    let p = HotPair { reads: AtomicU64::new(0), writes: AtomicU64::new(0) };
    p.hammer(10);
}
