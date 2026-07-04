// run-rustfix
//
// A6: proves the MachineApplicable path of the memory-ordering auto-fix.
// This fixture holds ONLY a discarded `fetch_add` (LF101) — a `LIKELY`-confidence
// case that maps to `Applicability::MachineApplicable`, so `cargo fix` rewrites
// `SeqCst` -> `Relaxed` and the fixed code recompiles clean (no diagnostic remains).
//
// Deliberately NO fence / compiler_fence and NO store-load-on-distinct-atomics
// pattern: either would trip `has_seqcst_barrier_protocol`, cap confidence to
// HEURISTIC (-> MaybeIncorrect), and the suggestion would no longer auto-apply.
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn main() {
    // LF101: result discarded -> no thread reads this value -> `Relaxed` suffices.
    NEXT_ID.fetch_add(1, Ordering::SeqCst);
}
