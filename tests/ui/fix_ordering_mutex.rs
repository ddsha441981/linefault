// run-rustfix
//
// A6: LF100 mutex-live -> MachineApplicable. A Mutex guard is live across the
// atomic access, so the lock already provides Acquire/Release and `Relaxed`
// suffices. `LIKELY` -> `MachineApplicable`, so `cargo fix` rewrites SeqCst.
//
// Single atomic, single `store`, no `load` -> `has_seqcst_barrier_protocol`
// stays false (no fence, no store-load-on-distinct-atomics), confidence stays
// LIKELY, and the Relaxed store recompiles clean.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn main() {
    let lock = Mutex::new(());
    let _guard = lock.lock().unwrap();
    // LF100: guard live over this access -> Relaxed is sufficient.
    COUNTER.store(5, Ordering::SeqCst);
}
