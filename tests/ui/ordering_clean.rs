// M7 (v0.5.0): "clean" ordering test — koi fence nahi, koi store-load protocol nahi.
// Maqsad: prove karna ki M2 barrier-guard over-trigger NAHI karta. In functions mein
// sirf ek atomic pe ya to load-only ya store-only hai, isliye Dekker/seqlock shape nahi
// banti — diagnostics bina "Do NOT downgrade" barrier-note ke aane chahiye.

use std::sync::atomic::{AtomicUsize, Ordering};

struct StoreOnly {
    flag: AtomicUsize,
}

impl StoreOnly {
    // sirf store — koi load nahi, koi fence nahi → clean LF100 store suggestion
    fn set(&self, v: usize) {
        self.flag.store(v, Ordering::SeqCst);
    }
}

struct LoadOnly {
    value: AtomicUsize,
}

impl LoadOnly {
    // sirf load — koi store nahi, koi fence nahi → clean LF100 load suggestion
    fn get(&self) -> usize {
        self.value.load(Ordering::SeqCst)
    }
}

fn main() {
    let s = StoreOnly { flag: AtomicUsize::new(0) };
    s.set(1);

    let l = LoadOnly { value: AtomicUsize::new(0) };
    let _ = l.get();
}
