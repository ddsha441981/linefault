// F9 follow-up (v0.5.4): LF203 must ALSO fire when the scoped closure captures a risky struct via
// INDIVIDUAL FIELD access (`shared.reads.fetch_add(..)`), not just a whole-struct method call.
//
// Rust edition >= 2021 RFC 2229 "disjoint closure captures" make the outer `thread::scope` closure
// capture `&shared.reads` / `&shared.writes` SEPARATELY (each `&AtomicU64`), so the owning struct
// never appears in the closure's `upvar_tys()`. v0.5.3's `scoped_capture.rs` used a whole-struct
// method call (`stats.tick()`) and therefore MASKED this gap — LF203 silently fell through to LF200
// on the (more common) field-access form. See `plan/spike_lf203_disjoint_capture.md`.
//
// The v0.5.4 fix resolves each capture PLACE's `base_ty` back to the owning struct, so this must now
// emit LF203 with `[Thread-Sharing: Confirmed (scoped reference capture)]`.

use std::sync::atomic::{AtomicU64, Ordering};

pub struct Shared {
    pub reads: AtomicU64,
    pub writes: AtomicU64,
}

fn main() {
    let shared = Shared {
        reads: AtomicU64::new(0),
        writes: AtomicU64::new(0),
    };

    // Field-access capture (NOT a whole-struct method call) — RFC 2229 splits this into two
    // disjoint `&AtomicU64` upvars; the fix must still trace them back to `Shared`.
    std::thread::scope(|s| {
        s.spawn(|| {
            shared.reads.fetch_add(1, Ordering::Relaxed);
        });
        shared.writes.fetch_add(1, Ordering::Relaxed);
    });
}
