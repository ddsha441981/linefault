// M7 (v0.5.0): M4 external-sync happens-before test.
// - `publish`: store SeqCst FOLLOWED BY spawn → store is published to the spawned thread,
//   so Release is sufficient. M4 → LIKELY.
// - `consume`: join FOLLOWED BY load SeqCst → load observes the joined thread's writes,
//   so Acquire is sufficient. M4 → LIKELY.
// Note: `FLAG` sirf ek atomic hai jise ek function store karta, doosra load — par DIFFERENT
// functions mein, isliye kisi ek function ke ander store+load dono nahi → M2 Dekker shape
// trigger NAHI hoti → koi barrier-note nahi.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

fn publish(flag: &Arc<AtomicUsize>) {
    // store happens-before the spawn → Release sufficient
    flag.store(1, Ordering::SeqCst);
    let f = Arc::clone(flag);
    let h = thread::spawn(move || {
        let _ = f;
    });
    let _ = h.join();
}

fn consume(flag: &Arc<AtomicUsize>) {
    let f = Arc::clone(flag);
    let h = thread::spawn(move || {
        let _ = f;
    });
    // join happens-before the load → Acquire sufficient
    let _ = h.join();
    let _ = flag.load(Ordering::SeqCst);
}

fn main() {
    let flag = Arc::new(AtomicUsize::new(0));
    publish(&flag);
    consume(&flag);
}
