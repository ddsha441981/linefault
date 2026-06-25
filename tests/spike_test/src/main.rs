// Step 0 Spike Test: Validates MIR-based field usage analysis
//
// This test file creates structs with impl methods that:
// 1. Access fields directly (reads/writes)
// 2. Access fields inside loops
// 3. Access fields inside nested loops
// 4. Perform atomic operations on fields
// 5. Have no impl methods (control case)
//
// Expected: The MIR spike lint should emit diagnostic notes showing
// accurate field usage statistics for each struct.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

// === Test Case 1: Basic field access in impl method ===
struct BasicCounter {
    count: AtomicU64,
    total: AtomicU64,
}

impl BasicCounter {
    fn increment(&self) {
        self.count.fetch_add(1, Ordering::Relaxed);
    }

    fn read_total(&self) -> u64 {
        self.total.load(Ordering::Relaxed)
    }
}

// === Test Case 2: Field access inside a loop ===
struct LoopyCounter {
    hot_field: AtomicU64,
    cold_field: AtomicU64,
}

impl LoopyCounter {
    fn hammer_hot(&self, iterations: u64) {
        for _ in 0..iterations {
            self.hot_field.fetch_add(1, Ordering::Relaxed);
        }
        // cold_field only accessed once — NOT in loop
        self.cold_field.store(iterations, Ordering::Relaxed);
    }
}

// === Test Case 3: Nested loop field access ===
struct MatrixWorker {
    progress: AtomicUsize,
    checksum: AtomicUsize,
}

impl MatrixWorker {
    fn process(&self, rows: usize, cols: usize) {
        for _r in 0..rows {
            for _c in 0..cols {
                self.progress.fetch_add(1, Ordering::Relaxed);
            }
            self.checksum.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// === Test Case 4: No impl methods (control — should have 0 usage) ===
struct PureDataStruct {
    a: AtomicU64,
    b: AtomicU64,
}

// === Test Case 5: Multiple impl methods accessing same field ===
struct SharedState {
    readers: AtomicUsize,
    writers: AtomicUsize,
}

impl SharedState {
    fn start_read(&self) {
        self.readers.fetch_add(1, Ordering::Acquire);
    }

    fn end_read(&self) {
        self.readers.fetch_sub(1, Ordering::Release);
    }

    fn start_write(&self) {
        self.writers.fetch_add(1, Ordering::Acquire);
    }
}

fn main() {}
