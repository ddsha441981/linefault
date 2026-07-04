// v0.6.1 (Cause B) — guard against over-fix. Excluding locks from the false-sharing
// primitive count must NOT suppress a genuine multi-atomic cluster that merely happens
// to also contain a lock. Here `a` and `b` are two real lock-free atomics co-located in
// one cache line → LF200 STILL fires; the `lock` is simply ignored, not the whole struct.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

struct Counters {
    a: AtomicU64,
    b: AtomicU64,
    lock: Mutex<()>,
}

impl Counters {
    fn bump(&self) {
        self.a.fetch_add(1, Ordering::Relaxed);
        self.b.fetch_add(1, Ordering::Relaxed);
    }
}

fn main() {
    let c = Counters { a: AtomicU64::new(0), b: AtomicU64::new(0), lock: Mutex::new(()) };
    c.bump();
}
