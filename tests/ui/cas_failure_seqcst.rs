// v0.6.4 (F-B) regression test: CAS failure-ordering SeqCst detection
//
// Before this fix, only the CAS success ordering (args[n-2]) was checked.
// Failure ordering (args[n-1]) was silently ignored. Now both are checked
// independently, each emitting its own LF100 warning.

use std::sync::atomic::{AtomicUsize, Ordering};

struct Counter {
    value: AtomicUsize,
}

impl Counter {
    // Case 1: success=Relaxed, failure=SeqCst → 1 warning (failure only)
    fn relax_success_seqcst_failure(&self) {
        let _ = self.value.compare_exchange(
            0, 1,
            Ordering::Relaxed,
            Ordering::SeqCst,   // failure = SeqCst → should warn
        );
    }

    // Case 2: both SeqCst → 2 warnings (success + failure)
    fn both_seqcst(&self) {
        let _ = self.value.compare_exchange(
            0, 1,
            Ordering::SeqCst,
            Ordering::SeqCst,   // both SeqCst → both should warn
        );
    }

    // Case 3: success=SeqCst, failure=Relaxed → 1 warning (success only, existing behavior)
    fn seqcst_success_relaxed_failure(&self) {
        let _ = self.value.compare_exchange(
            0, 1,
            Ordering::SeqCst,
            Ordering::Relaxed,  // failure = Relaxed → no warn
        );
    }
}

fn main() {}
