use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct AsyncSignal {
    rx_count: AtomicUsize,
    tx_count: AtomicUsize,
}

struct Hook<T> {
    inner: T,
}

trait Wake {
    fn wake(&self);
}

impl Wake for AsyncSignal {
    fn wake(&self) {
        self.rx_count.fetch_add(1, Ordering::Relaxed);
        self.tx_count.fetch_add(1, Ordering::Relaxed);
    }
}

fn main() {
    let signal = Arc::new(Hook {
        inner: AsyncSignal {
            rx_count: AtomicUsize::new(0),
            tx_count: AtomicUsize::new(0),
        },
    });

    let s1 = signal.clone();
    std::thread::spawn(move || {
        s1.inner.wake();
    });
}
