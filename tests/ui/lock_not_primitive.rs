// v0.6.1 (Cause B): blocking locks (Mutex/RwLock/Condvar) are NOT lock-free
// false-sharing primitives. `Inner` has exactly ONE real atomic (`state`) plus a
// `Mutex` and a `Condvar`. Before v0.6.1 the lock + cvar were counted as concurrent
// primitives → 3-primitive cluster → LF200 VERY_HIGH false positive (the parking-lot
// `parker::Inner` / `wait_group::Inner` shape). After excluding BlockingSync, only
// `state` remains → below the `>= 2` co-location gate → NO LF200.
//
// The lock-vs-data concern is still reachable via the opt-in LINEFAULT_GUARDED_DATA lint.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

struct Inner {
    state: AtomicUsize,
    lock: Mutex<()>,
    cvar: Condvar,
}

impl Inner {
    fn park(&self) {
        // hammer the ONE real atomic — under the old logic the co-located lock/cvar
        // still pushed this into an LF200 cluster.
        self.state.fetch_add(1, Ordering::Relaxed);
        let _g = self.lock.lock().unwrap();
        self.state.store(0, Ordering::Relaxed);
    }
}

fn main() {
    let inner = Inner {
        state: AtomicUsize::new(0),
        lock: Mutex::new(()),
        cvar: Condvar::new(),
    };
    inner.park();
}
