// F9 (v0.5.3) regression: LF203 "scoped reference capture" must fire on a `std::thread::scope`
// that captures a risky struct by reference. Before v0.5.3 the detector anchored on the inner
// `Scope::spawn`, which is inlined out of optimized_mir in optimized builds (opt-level dependent),
// so LF203 silently died and this fell through to LF200.
//
// The v0.5.3 fix anchors on the OUTER `std::thread::scope` call (present at every opt level); by
// capture propagation the risky struct sits in the outer `|s| {…}` closure's upvars. This must
// now emit LF203 with `[Thread-Sharing: Confirmed (scoped reference capture)]`.

use std::sync::atomic::{AtomicU64, Ordering};

pub struct Stats {
    pub a: AtomicU64,
    pub b: AtomicU64,
}

impl Stats {
    pub fn tick(&self) {
        self.a.fetch_add(1, Ordering::Relaxed);
        self.b.fetch_add(1, Ordering::Relaxed);
    }
}

fn main() {
    let stats = Stats {
        a: AtomicU64::new(0),
        b: AtomicU64::new(0),
    };
    stats.tick();

    std::thread::scope(|s| {
        s.spawn(|| stats.tick());
    });
}
