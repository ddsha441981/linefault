#![feature(register_tool)]
#![register_tool(linefault)]
#![warn(linefault)]
#![warn(linefault::linefault_guarded_data)]
#![allow(dead_code)]
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

// BAD: These two atomics will likely be placed next to each other and share a cache line
struct BadStruct {
    a: AtomicUsize,
    b: AtomicUsize,
}

// GOOD: Padded with proper alignment (128 bytes)
#[repr(align(128))]
struct AlignedAtomic(AtomicUsize);

struct GoodStructAligned {
    a: AtomicUsize,
    b: AlignedAtomic,
}

// GOOD: Only one concurrent primitive, no risk of false sharing with another primitive
struct OnlyOne {
    a: AtomicUsize,
    b: usize,
}

// BAD: Mutex and Atomic in the same struct
struct BadMixed {
    m: Mutex<usize>,
    a: AtomicUsize,
}

// BAD ALIGNED: The struct is aligned, but fields are still next to each other!
// This should test the "[Alignment: Confirmed]" path.
#[repr(align(128))]
struct BadStructAligned {
    a: AtomicUsize,
    b: AtomicUsize,
}

// The Ultimate Boss Test: Synthetic RwLock repro
struct SyntheticRwLock<T> {
    inner: Mutex<()>, 
    data: T,         
}

// NEW CASE: Sharded Counters (Array False Sharing)
// Currently our tool might skip arrays, but adding it for future roadmap validation
struct Sharded {
    counters: [AtomicUsize; 8],
}

// NEW CASE: Deeply Nested Primitives
struct DeepWrapper {
    padding: [u8; 1000], // 1000 bytes padding
    inner: AtomicUsize,  // primitive is at offset 1000
}

struct DeepFalseSharing {
    a: AtomicUsize,      // primitive at offset 0
    w: DeepWrapper,      // Wrapper at offset 8, primitive at offset 1008
}

struct AnotherDeepWrapper {
    inner: AtomicUsize,
    more_padding: [u8; 1000],
}

#[repr(C)]
struct DeepFalseSharingReal {
    a: AtomicUsize,
    w: AnotherDeepWrapper, // primitive at offset 8
}

fn main() {
    let _a = BadStruct { a: AtomicUsize::new(0), b: AtomicUsize::new(0) };
    let _b = GoodStructAligned { a: AtomicUsize::new(0), b: AlignedAtomic(AtomicUsize::new(0)) };
    let _c = OnlyOne { a: AtomicUsize::new(0), b: 0 };
    let _d = BadMixed { m: Mutex::new(0), a: AtomicUsize::new(0) };
    let _e = BadStructAligned { a: AtomicUsize::new(0), b: AtomicUsize::new(0) };
    let _f = SyntheticRwLock { inner: Mutex::new(()), data: 100 };
    let _g = Sharded { counters: [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)] };
    let _h = DeepFalseSharing { a: AtomicUsize::new(0), w: DeepWrapper { padding: [0; 1000], inner: AtomicUsize::new(0) } };
    let _i = DeepFalseSharingReal { a: AtomicUsize::new(0), w: AnotherDeepWrapper { inner: AtomicUsize::new(0), more_padding: [0; 1000] } };
}
