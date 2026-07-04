// v0.6.2 (Cause A / D2-a, D3 — usage-gated LF200): a struct with two co-located atomics
// but NO impl methods that touch them has zero observed intra-crate usage. Under the
// v0.4.1 "uncapped severity" design this scored VERY_HIGH and fired LF200 — an overclaim,
// since the usage-aware lint had no usage. It is now demoted to the honest low-confidence
// LF201 "structural-only" hint instead. (No confirmed cross-thread evidence, not
// const-generic, not thread-local → the plain zero-usage path.)
//
// Expect: LF201 [Structural-only], NOT LF200. (The generic LINEFAULT structural heuristic
// still clusters the two fields — that is a separate, lower-confidence lint.)

use std::sync::atomic::AtomicU64;

struct StructuralOnly {
    x: AtomicU64,
    y: AtomicU64,
}

fn main() {
    let _ = StructuralOnly { x: AtomicU64::new(0), y: AtomicU64::new(0) };
}
