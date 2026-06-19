# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased] - 2026-06-19

### Added
- **Opt-in `guarded_data` Lint:** Added a new opt-in lint variant (`linefault::linefault_guarded_data`) to detect cache-line false sharing between a lock primitive (like `Mutex` or `Atomic`) and any non-primitive data field. This specifically targets lock-guarded payloads like the `rust-lang/rust#117470` RwLock false-sharing bug.
- **Dual-Dimension Confidence Tags:** Warning messages are now prefixed with two distinct confidence labels:
  - `[Type Confidence]`: Identifies whether types were resolved perfectly (`High`) or through mock generic substitutions (`Estimate (T substituted)`).
  - `[Alignment]`: Identifies whether the struct explicitly guarantees offset padding with `#[repr(align(128))]` (`Confirmed`) or relies purely on compiler packing (`Unconfirmed`).
- **Generic Dummy Substitution:** Implemented safe substitution for generic types (`T -> ()`, lifetimes -> `'erased`, constants -> `true`) to resolve monomorphization panics when calculating memory layouts of generic structs.
- **CI Workflows:** Added automated GitHub Actions workflows for continuous integration testing.

### Changed
- Refactored `src/lib.rs` from using `dylint_linting::declare_late_lint!` to manual `dylint_library!` registration to support exporting multiple concurrent lints.
- Updated `ui/main.rs` and `dummy/src/main.rs` tests to cover advanced dual-dimension confidence and `guarded_data` paths.

### Fixed
- Fixed panic `tcx.layout_of(Ty)` when the linter attempted to process generic generic fields.
- Fixed an issue where the `[High Confidence]` text misleadingly contradicted help messages advising alignment padding.
