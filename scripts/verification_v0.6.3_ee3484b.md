# LineFault v0.6.3 — Verification Report

| Field | Value |
|-------|-------|
| Date | 2026-07-04 23:16:04 IST |
| Branch | `fix/verification-script-counting` |
| Commit | `ee3484b fix(v0.6.3): correct verification harness counting + self-identifying reports` |

## Per-crate detail


## Summary

| Crate | Status | Warn | LF200 | LF201 | LF10x | LF20x | PH4 | ICE | Exit |
|-------|:------:|-----:|------:|------:|------:|------:|----:|----:|-----:|
| dashmap | PASS | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| parking_lot | PASS | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| crossbeam | PASS | 124 | 3 | 7 | 102 | 0 | 6 | 0 | 0 |
| hashbrown | PASS | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| pulse_map | PASS | 2 | 1 | 0 | 0 | 0 | 0 | 0 | 0 |
| rayon | PASS | 26 | 3 | 2 | 11 | 0 | 1 | 0 | 0 |
| tokio | PASS | 120 | 10 | 17 | 54 | 0 | 5 | 0 | 0 |
| torture_test | PASS | 23 | 0 | 6 | 0 | 3 | 0 | 0 | 1 |
| torture_tests | PASS | 21 | 0 | 8 | 0 | 0 | 0 | 0 | 1 |
| warp | PASS | 53 | 6 | 12 | 15 | 0 | 1 | 0 | 0 |
| **TOTAL** | **10/10** | **369** | **23** | **52** | **182** | **3** | **13** | **0** | — |

**Result:** ✅ all 10 crates passed — 0 panics/ICE.
