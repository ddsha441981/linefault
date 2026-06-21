# Changelog

All notable changes to this project will be documented in this file.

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
