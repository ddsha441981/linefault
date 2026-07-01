// M7 (v0.5.0): M3 mutex-guard liveness test.
// `guard` ek MutexGuard hai jo atomic access se PEHLE bind hota hai aur uske scope ke ander
// atomic touch hota hai → guard live hai → M3 ise `LIKELY` deta hai (Relaxed sufficient,
// kyunki lock boundaries ordering dete hain). Koi store-load protocol / fence nahi → koi
// barrier-note nahi.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

struct Shared {
    lock: Mutex<()>,
    counter: AtomicUsize,
}

impl Shared {
    fn bump(&self) {
        let guard = self.lock.lock().unwrap();
        // guard is live here — atomic protected by the lock
        self.counter.store(1, Ordering::SeqCst);
        drop(guard);
    }
}

fn main() {
    let s = Shared { lock: Mutex::new(()), counter: AtomicUsize::new(0) };
    s.bump();
}
