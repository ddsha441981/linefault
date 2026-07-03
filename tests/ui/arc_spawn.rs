// F8 (v0.5.3) regression: LF202 "Arc + spawn" must fire on the most common Arc-sharing
// idiom. On this toolchain `Arc::clone(&x)` (and `x.clone()`) lower in optimized_mir to the
// TRAIT method `std::clone::Clone::clone` with `Self = Arc<T>` in generic_args[0]. Before
// v0.5.3, `is_arc_clone` bailed (inherent-path string mismatch + `impl_container() == None`
// for a trait method), so `clone_site` was never recorded and this fell through to LF200
// instead of the strong confirmed-cross-thread LF202.
//
// After the detection fix this must emit LF202 with `[Thread-Sharing: Confirmed (Arc + spawn)]`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub struct Counters {
    pub a: AtomicU64,
    pub b: AtomicU64,
}

impl Counters {
    pub fn bump(&self) {
        self.a.fetch_add(1, Ordering::Relaxed);
        self.b.fetch_add(1, Ordering::Relaxed);
    }
}

fn main() {
    let c = Arc::new(Counters {
        a: AtomicU64::new(0),
        b: AtomicU64::new(0),
    });
    c.bump();

    // Arc::clone + spawn → confirmed cross-thread sharing of a risky struct.
    let c2 = Arc::clone(&c);
    std::thread::spawn(move || {
        c2.bump();
    });
}
