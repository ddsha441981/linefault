// M7 (v0.5.0): CAS support test — `compare_exchange` / `compare_exchange_weak`.
// v0.4.6 tak ye poori tarah skip the. v0.6.4 (F-B) se dono success-ordering (args[n-2])
// aur failure-ordering (args[n-1]) SeqCst detect hote hain — LF100 fire hota hai with
// AcqRel (success) / Acquire (failure) suggestion. Koi fence/store-load protocol nahi
// hai yahan → koi barrier-note nahi.

use std::sync::atomic::{AtomicUsize, Ordering};

struct RefCount {
    count: AtomicUsize,
}

impl RefCount {
    // success = SeqCst (flag hona chahiye), failure = Relaxed (touch nahi)
    fn try_bump(&self, cur: usize) -> bool {
        self.count
            .compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
    }

    // weak variant bhi detect hona chahiye
    fn try_bump_weak(&self, cur: usize) -> bool {
        self.count
            .compare_exchange_weak(cur, cur + 1, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
    }
}

fn main() {
    let rc = RefCount { count: AtomicUsize::new(0) };
    let _ = rc.try_bump(0);
    let _ = rc.try_bump_weak(1);
}
