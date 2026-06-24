use std::sync::atomic::{AtomicUsize, Ordering, fence, compiler_fence};

fn main() {
    let counter = AtomicUsize::new(0);

    // LF101: Result discarded
    counter.fetch_add(1, Ordering::SeqCst);

    // LF100: Result used
    let _x = counter.load(Ordering::SeqCst);

    // LF100: Store
    counter.store(10, Ordering::SeqCst);

    // LF102: Fences
    fence(Ordering::SeqCst);
    compiler_fence(Ordering::SeqCst);

    // OK: Relaxed is fine
    counter.fetch_add(1, Ordering::Relaxed);
    
    // OK: Inside unsafe block
    unsafe {
        counter.fetch_add(1, Ordering::SeqCst);
    }
}
