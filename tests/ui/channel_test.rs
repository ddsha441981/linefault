use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

pub struct SharedData {
    pub a: AtomicUsize,
    pub b: AtomicUsize,
}

impl SharedData {
    pub fn do_work(&self) {
        self.a.fetch_add(1, Ordering::SeqCst);
        self.b.fetch_add(1, Ordering::SeqCst);
    }
}

fn main() {
    let (tx, _rx) = mpsc::channel();
    let data = Arc::new(SharedData {
        a: AtomicUsize::new(0),
        b: AtomicUsize::new(0),
    });
    
    // Usage to bump score
    data.do_work();
    
    // Send Arc wrapped data. Should trigger LF202 with channel_send_site.
    let _ = tx.send(data);
}
