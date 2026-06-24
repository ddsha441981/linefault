use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;

struct FalseShared {
    a: AtomicU64,  // thread 1 isko touch karega
    b: AtomicU64,  // thread 2 isko touch karega
    // dono same cache line pe hain — LineFault v1 yahi flag karta hai
}

fn main() {
    let data = Arc::new(FalseShared {
        a: AtomicU64::new(0),
        b: AtomicU64::new(0),
    });

    let d1 = data.clone();
    let d2 = data.clone();

    let t1 = thread::spawn(move || {
        for _ in 0..10_000_000 {
            d1.a.fetch_add(1, Ordering::SeqCst);
        }
    });

    let t2 = thread::spawn(move || {
        for _ in 0..10_000_000 {
            d2.b.fetch_add(1, Ordering::SeqCst);
        }
    });

    t1.join().unwrap();
    t2.join().unwrap();
}
