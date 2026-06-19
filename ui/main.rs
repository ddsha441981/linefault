#![feature(register_tool)]
#![register_tool(linefault)]
#![warn(linefault)]
#![warn(linefault::linefault_guarded_data)]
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

fn main() {}

// Synthetic repro for rust-lang/rust#117470
struct SyntheticRwLock<T> {
    inner_state: AtomicUsize, // Represents the internal lock state
    data: std::cell::UnsafeCell<T>, // Represents the user payload
}
