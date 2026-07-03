// F3 (v0.5.2) regression: enum structural_score must use the SAME span-ladder as the
// struct path, not an `align >= cache_line => 100` shortcut.
//
// Before v0.5.2 the enum path had an extra leading branch:
//     if struct_align >= cache_line_size { 100 } else { <span ladder> }
// which was a leftover from before v0.4.3 "alignment decouple" (the struct path had
// already dropped the aligned-struct +100 inflation). So an aligned enum whose atomics
// are actually FAR apart (wide span, low false-sharing risk) was still scored 100.
//
// This fixture pins the fix: `#[repr(C, align(128))]` makes struct_align == 128 (so the
// buggy shortcut WOULD fire), but the two atomics are ~120 bytes apart (span > 96), so
// the correct span-ladder gives the lowest structural score, not 100.

use std::sync::atomic::{AtomicU64, Ordering};

#[repr(C, align(128))]
enum Wide {
    // Two hot atomics separated by padding so their offset span is wide.
    Pair {
        head: AtomicU64,
        _pad: [u8; 120],
        tail: AtomicU64,
    },
}

impl Wide {
    fn hammer(&self, n: u64) {
        // single-variant enum: irrefutable `let` destructure (avoids the
        // `irrefutable_let_patterns` lint that an `if let` would emit).
        let Wide::Pair { head, tail, .. } = self;
        for _ in 0..n {
            head.fetch_add(1, Ordering::Relaxed);
            tail.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn main() {}
