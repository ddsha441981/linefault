use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

// Case 1: Const Array Sharding -> Should trigger LF204
pub struct CounterArray<const N: usize> {
    flags: [AtomicBool; N]
}
impl<const N: usize> CounterArray<N> {
    pub fn touch(&self) {
        self.flags[0].store(true, Ordering::Relaxed);
        self.flags[1].store(true, Ordering::Relaxed);
    }
}

// Case 2: Const Padding, genuinely inert (usage = 0) -> Should NOT trigger LF204 (or suppressed)
#[repr(C, align(128))]
pub struct Padded<const N: usize> {
    a: AtomicUsize,
    _pad: [u8; N],
    b: AtomicUsize,
}
impl<const N: usize> Padded<N> {
    pub fn touch(&self) {
        self.a.store(1, Ordering::Relaxed);
        self.b.store(2, Ordering::Relaxed);
    }
}

// Case 3: Const Padding, genuinely live data (usage > 0) -> Should trigger LF204
#[repr(C)]
pub struct LiveData<const N: usize> {
    a: AtomicUsize,
    data: [u8; N],
    b: AtomicUsize,
}
impl<const N: usize> LiveData<N> {
    pub fn touch(&mut self) {
        self.a.store(1, Ordering::Relaxed);
        self.b.store(2, Ordering::Relaxed);
        self.data[0] = 1;
    }
}

// Case 4: Non-integer const generic (bool) -> substitute false, no ICE, maybe LF204 if small
pub struct Flagged<const B: bool> {
    a: AtomicUsize,
    b: AtomicUsize,
}
impl<const B: bool> Flagged<B> {
    pub fn touch(&self) {
        self.a.store(1, Ordering::Relaxed);
        self.b.store(2, Ordering::Relaxed);
    }
}

// Case 5: Non-integer const generic (char) -> silently skip, no ICE
pub struct Chared<const C: char> {
    a: AtomicUsize,
    b: AtomicUsize,
}
impl<const C: char> Chared<C> {
    pub fn touch(&self) {
        self.a.store(1, Ordering::Relaxed);
        self.b.store(2, Ordering::Relaxed);
    }
}

fn main() {}
