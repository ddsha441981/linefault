// run-rustfix
//
// A6: LF100 sync-ordered -> MachineApplicable, both directions:
//   - a `store` published BEFORE a `spawn`  -> `Release` suffices;
//   - a `load` performed AFTER a `join`      -> `Acquire` suffices.
// Both are `LIKELY` -> `MachineApplicable`, so `cargo fix` rewrites SeqCst.
//
// Store and load are on the SAME atomic (`FLAG`): the barrier-protocol guard's
// Dekker check only trips on a store + a load on DISTINCT atomics, so a single
// receiver keeps confidence LIKELY. The spawned closure touches no atomic.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

static FLAG: AtomicUsize = AtomicUsize::new(0);

fn main() {
    // LF100: store happens-before the spawn -> Release.
    FLAG.store(1, Ordering::SeqCst);
    let h = thread::spawn(|| {});
    h.join().unwrap();
    // LF100: load happens-after the join -> Acquire.
    let _v = FLAG.load(Ordering::SeqCst);
}
