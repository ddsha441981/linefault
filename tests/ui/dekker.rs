// M7 (v0.5.0): Dekker / store-buffering pattern — genuinely SeqCst-dependent.
// Ek hi function mein flag0 pe `store` + flag1 pe `load` (distinct receivers) hai —
// ye woh store-load shape hai jise total order (SeqCst) chahiye. M2 guard ise detect
// karke downgrade ko SUPPRESS karega: har diagnostic pe "Do NOT downgrade" barrier-note
// aur confidence HEURISTIC (kabhi MachineApplicable nahi, v0.6.0 mein).

use std::sync::atomic::{AtomicBool, Ordering};

static FLAG0: AtomicBool = AtomicBool::new(false);
static FLAG1: AtomicBool = AtomicBool::new(false);

// Thread 0 ka critical-section entry (Dekker): apna flag set karo, phir doosre ka padho.
// store(FLAG0) + load(FLAG1) ek hi scope mein → SeqCst required.
fn enter_thread0() -> bool {
    FLAG0.store(true, Ordering::SeqCst);
    !FLAG1.load(Ordering::SeqCst)
}

fn main() {
    let _ = enter_thread0();
}
