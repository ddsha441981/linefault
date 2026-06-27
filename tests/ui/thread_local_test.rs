use std::sync::atomic::{AtomicUsize, Ordering};
use std::cell::RefCell;

pub struct TlsData {
    pub a: AtomicUsize,
    pub b: AtomicUsize,
}

impl TlsData {
    pub fn do_work(&self) {
        self.a.fetch_add(1, Ordering::SeqCst);
        self.b.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    static MY_TLS_DATA: RefCell<TlsData> = RefCell::new(TlsData {
        a: AtomicUsize::new(0),
        b: AtomicUsize::new(0),
    });
}

pub struct GenuineSharedData {
    pub a: AtomicUsize,
    pub b: AtomicUsize,
}

impl GenuineSharedData {
    pub fn do_work(&self) {
        self.a.fetch_add(1, Ordering::SeqCst);
        self.b.fetch_add(1, Ordering::SeqCst);
    }
}

thread_local! {
    static MY_GENUINE_DATA: RefCell<GenuineSharedData> = RefCell::new(GenuineSharedData {
        a: AtomicUsize::new(0),
        b: AtomicUsize::new(0),
    });
}

fn external_api(data: &GenuineSharedData) {
    // some external usage that makes the struct seem heavily used
    data.do_work();
    data.do_work();
}

fn main() {
    // 1. Only TLS used -> triggers LF201 suppression
    MY_TLS_DATA.with(|d| {
        d.borrow().do_work();
    });

    // 2. Both TLS and genuinely shared elsewhere -> globally suppressed
    MY_GENUINE_DATA.with(|d| {
        d.borrow().do_work();
    });
    
    let shared = GenuineSharedData {
        a: AtomicUsize::new(0),
        b: AtomicUsize::new(0),
    };
    
    // Genuinely shared via reference to external API, which could be anything.
    // This bumps usage score to trigger LF200, but LF200 should be globally suppressed by LF201.
    external_api(&shared);
}
