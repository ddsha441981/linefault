# LineFault v0.6.4 — Verification Report

| Field | Value |
|-------|-------|
| Date | 2026-08-25 05:33:02 IST |
| Branch | `fix/v0.6.4-enum-usage-isolation` |
| Commit | `ab40ba3 release(v0.6.4): CHANGELOG + version bump` |

## Per-crate detail

### dashmap — PASS (2s, panel `366ce7e`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 0 |
| Panics/ICE | 0 |
| LF200 hits | 0 (unique structs: 0) |
| LF201 hits | 0 (unique structs: 0) |
| LF204 hits | 0 |
| LF100/101/102 hits | 0 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 0 |
| Nesting notes | 0 |
| Exit code | 0 (expected 0) |

### hashbrown — PASS (1s, panel `33adaf6`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 0 |
| Panics/ICE | 0 |
| LF200 hits | 0 (unique structs: 0) |
| LF201 hits | 0 (unique structs: 0) |
| LF204 hits | 0 |
| LF100/101/102 hits | 0 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 0 |
| Nesting notes | 0 |
| Exit code | 0 (expected 0) |

### parking_lot — PASS (2s, panel `d20d71e`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 0 |
| Panics/ICE | 0 |
| LF200 hits | 0 (unique structs: 0) |
| LF201 hits | 0 (unique structs: 0) |
| LF204 hits | 0 |
| LF100/101/102 hits | 0 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 0 |
| Nesting notes | 0 |
| Exit code | 0 (expected 0) |

### pulse_map — PASS (1s, panel `local`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 2 |
| Panics/ICE | 0 |
| LF200 hits | 1 (unique structs: 1) |
| LF201 hits | 0 (unique structs: 0) |
| LF204 hits | 0 |
| LF100/101/102 hits | 0 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 0 |
| Nesting notes | 0 |
| Exit code | 0 (expected 0) |

### torture_test — PASS (1s, panel `local`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 23 |
| Panics/ICE | 0 |
| LF200 hits | 0 (unique structs: 0) |
| LF201 hits | 6 (unique structs: 6) |
| LF204 hits | 1 |
| LF100/101/102 hits | 0 |
| LF202/203 hits | 3 |
| Phase4 generic tags | 0 |
| Nesting notes | 0 |
| Exit code | 1 (expected 1) |

### torture_tests — PASS (0s, panel `local`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 21 |
| Panics/ICE | 0 |
| LF200 hits | 0 (unique structs: 0) |
| LF201 hits | 8 (unique structs: 2) |
| LF204 hits | 1 |
| LF100/101/102 hits | 0 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 0 |
| Nesting notes | 0 |
| Exit code | 1 (expected 1) |

### crossbeam — PASS (1s, panel `05f9478b`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 128 |
| Panics/ICE | 0 |
| LF200 hits | 3 (unique structs: 3) |
| LF201 hits | 7 (unique structs: 7) |
| LF204 hits | 0 |
| LF100/101/102 hits | 106 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 6 |
| Nesting notes | 0 |
| Exit code | 0 (expected 0) |

### rayon — PASS (4s, panel `9254f19`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 26 |
| Panics/ICE | 0 |
| LF200 hits | 3 (unique structs: 3) |
| LF201 hits | 2 (unique structs: 2) |
| LF204 hits | 0 |
| LF100/101/102 hits | 11 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 1 |
| Nesting notes | 0 |
| Exit code | 0 (expected 0) |

### tokio — PASS (10s, panel `66e29121`)

| Metric | Value |
|--------|-------|
| Warnings (headers) | 135 |
| Panics/ICE | 0 |
| LF200 hits | 10 (unique structs: 10) |
| LF201 hits | 17 (unique structs: 17) |
| LF204 hits | 0 |
| LF100/101/102 hits | 69 |
| LF202/203 hits | 0 |
| Phase4 generic tags | 5 |
| Nesting notes | 0 |
| Exit code | 0 (expected 0) |


## Summary

| Crate | Status | Warn | LF200 | LF201 | LF10x | LF20x | PH4 | ICE | Exit |
|-------|:------:|-----:|------:|------:|------:|------:|----:|----:|-----:|
| dashmap | PASS | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| hashbrown | PASS | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| parking_lot | PASS | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| pulse_map | PASS | 2 | 1 | 0 | 0 | 0 | 0 | 0 | 0 |
| torture_test | PASS | 23 | 0 | 6 | 0 | 3 | 0 | 0 | 1 |
| torture_tests | PASS | 21 | 0 | 8 | 0 | 0 | 0 | 0 | 1 |
| crossbeam | PASS | 128 | 3 | 7 | 106 | 0 | 6 | 0 | 0 |
| rayon | PASS | 26 | 3 | 2 | 11 | 0 | 1 | 0 | 0 |
| tokio | PASS | 135 | 10 | 17 | 69 | 0 | 5 | 0 | 0 |
| **TOTAL** | **9/9** | **335** | **17** | **40** | **186** | **3** | **12** | **0** | — |

**Result:** ✅ all 9 crates passed — 0 panics/ICE.
