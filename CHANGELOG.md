# Changelog

All notable changes to this project will be documented in this file.

## [0.2.0] - 2026-06-24
### Added
- **Memory Ordering Static Analysis Engine**: Introduced a new suite of lints to detect over-specified `Ordering::SeqCst` usages, saving CPU cycles on heavy memory barriers.
  - `[LF100]`: Detects `SeqCst` on stores/loads/swaps where `Acquire`/`Release` is sufficient.
  - `[LF101]`: Identifies pure monotonic counters (discarded results) and suggests `Ordering::Relaxed`.
  - `[LF102]`: Detects explicit `std::sync::atomic::fence(Ordering::SeqCst)` that emit heavy global barriers unnecessarily.
- **Architecture-Aware Warnings**: Dynamically detects the target compilation architecture (e.g., `aarch64` vs `x86_64`) and provides accurate hardware instructions and cycle counts (e.g., `dmb ish` vs `lock; mfence`).
- **Custom Latency Configuration**: Users can now override default cycle latencies via a `~/.linefault/latency.toml` configuration file, ensuring hardware-accurate analysis for specific production environments.
- **Confidence Level Reporting**: Memory ordering warnings now report deterministic `HIGH` or `MEDIUM` confidence levels based on structural scope context (e.g., pure counters vs cross-thread loads).
- **Mutex Scope Heuristic**: Automatically detects if an atomic operation is executed within a lock-guarded scope (`Mutex` or `RwLock`). If found, dynamically upgrades confidence to `HIGH` and suggests `Ordering::Relaxed` since the lock provides implicit Acquire/Release barriers.
- **External Synchronization Heuristic**: Detects if an atomic operation is bracketed by external synchronization like `std::thread::spawn/join` or channel `send/recv`. Upgrades confidence to `HIGH` and suggests `Release` or `Acquire` because the synchronization provides happens-before ordering.
- **Estimated Gain Calculation**: Warning diagnostics now calculate and print the estimated percentage reduction in barrier overhead (e.g., `estimated gain: ~100% reduction`).
- **Dylint UI Test Suite**: Fully integrated `.stderr` UI testing framework inside `tests/ui/` to guarantee future stability and automatically detect lint regressions.

### Changed
- Enhanced the linting engine to automatically skip atomic operations located inside user-provided `unsafe {}` blocks to reduce false positives.
- **False Positive Elimination in Mutex Scopes**: Removed naive method name heuristics (`.lock()`, `.read()`, `.write()`) which caused false positives on file I/O and streams. The Mutex Scope Heuristic now strictly relies on compiler type-checking for `MutexGuard` and `RwLockGuard` structures.

## [0.1.0] - 2026-06-20

### Added
- **Enum Variant Analysis:** Added full support for detecting false sharing within Enum variants. The engine now uses `for_variant` layout queries to compute proper byte offsets including discriminant tags, detecting concurrent primitives clustered within the same variant.
- **Soundness Guard (`linefault_packed_atomic`):** Added a `Deny`-by-default lint to catch concurrency primitives (like `AtomicUsize`) placed inside `#[repr(packed)]` structs, preventing critical misaligned atomic operations.
- **Definitive Sync Rescue Logic:** Replaced naive `!has_generics` filtering with `adt_has_sync_rescue`. The linter now securely queries the compiler's trait environment to verify explicit `unsafe impl Sync` for thread-local primitives hidden within `UnsafeCell` (e.g., Crossbeam inner blocks, Tokio wait queues).
- **Semantic Primitive Detection:** Removed fragile string-matching (`"Atomic"`, `"Mutex"`). The linter now hooks directly into the compiler's typing environment (`!ty.is_freeze`) to automatically detect *any* struct containing an `UnsafeCell` (e.g., custom locks, `parking_lot`, `spin`).
- **Deep Recursive AST Crawling:** Implemented a robust `get_primitives_recursive` crawler. It flattens deeply nested structs to calculate the true byte offsets of primitives hidden inside wrappers, completely bypassing padding boundaries.
- **Array Sharding Lint:** Added the new `linefault_array_sharding` lint. It natively detects anti-patterns like `[AtomicUsize; 8]` and warns if the array element size is smaller than the target architecture's cache line size.
- **Opt-in `guarded_data` Lint:** Added a new opt-in lint variant (`linefault::linefault_guarded_data`) to detect cache-line false sharing between a lock primitive (like `Mutex` or `Atomic`) and any non-primitive data field. This specifically targets lock-guarded payloads like the `rust-lang/rust#117470` RwLock false-sharing bug.

### Changed
- **Smarter Generic Substitution:** Replaced the optimistic `()` substitution with a pessimistic `[u8; CACHE_LINE_SIZE]` substitution for generic `T`. This prevents the linter from underestimating generic boundaries and hiding false-sharing.
- **Span-Based Clustered Reporting:** Replaced noisy pairwise false-sharing checks with intelligent span-based clustering. If multiple fields fall within a combined memory span strictly less than the cache line size, they are grouped into a single, comprehensive warning to avoid combinatorial warning explosion.
- **Diagnostic Polish:** Added notes warning users when `repr(Rust)` reorders fields from their declaration order.
- **Dual-Dimension Confidence Tags:** Warning messages are now prefixed with two distinct confidence labels:
  - `[Type Confidence]`: Identifies whether types were resolved perfectly (`High`) or through mock generic substitutions (`Estimate (T substituted)`).
  - `[Alignment]`: Identifies whether the struct explicitly guarantees offset padding with `#[repr(align(128))]` (`Confirmed`) or relies purely on compiler packing (`Unconfirmed`).
- **CI Workflows:** Added automated GitHub Actions workflows for continuous integration testing.
- Refactored `src/lib.rs` from using `dylint_linting::declare_late_lint!` to manual `dylint_library!` registration to support exporting multiple concurrent lints.
- Updated `ui/main.rs` and `dummy/src/main.rs` tests to cover advanced dual-dimension confidence and `guarded_data` paths.

### Validated
- **Empirical "Acid Tests":** Validated the linter's structural analysis against industry-standard crates (`tokio`, `rayon`, `crossbeam`, `flume`, `parking_lot`, `lock_api`). Confirmed valid false-sharing structural flaws in `lock_api::RawReentrantMutex`, `flume::Shared`, and `rayon_core::Registry`, while suppressing noise for safe types.

### Fixed
- Fixed panic `tcx.layout_of(Ty)` when the linter attempted to process generic generic fields.
- Fixed an issue where the `[High Confidence]` text misleadingly contradicted help messages advising alignment padding.
