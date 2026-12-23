# Changelog

All notable changes to this project will be documented in this file.

- - -

## [0.6.5] - 2026-12-23
### Theme: toolchain unblock + repository hygiene (no lint behaviour change)
Upstream `rust-clippy` renamed its default branch `master` → `main` (Dec 2026), which broke fresh
`dylint` 6.0.1 driver builds. This release moves to dylint 6.3.2, adds secret scanning and changelog
automation. No lint logic changed — LF diagnostics are identical to v0.6.4.

### Infrastructure
- **dylint 6.0.1 → 6.3.2** (`Cargo.toml`, `Cargo.lock`, `.github/workflows/ci.yml`, `README.md`):
  upstream `dylint_internal 6.0.1` resolves Clippy's default branch as `master`, which broke
  driver builds after `rust-clippy` renamed it to `main` (Dec 2026). dylint 6.3.0 added
  `main` support and a `DYLINT_CLIPPY_REPO` override. Pinned to `=6.3.2` because 6.4.0+ require
  rustc 1.98 while the project's `rust-toolchain` is nightly-2026-04-16 (rustc 1.97).
- **CI:** `cargo install --locked cargo-dylint@6.3.2 dylint-link@6.3.2` (`--locked` avoids pulling
  newer `cargo-util` releases that need rustc 1.98).
- **Secret scanning:** `.github/workflows/gitleaks.yml` runs gitleaks on every push/PR to `main`.
- **Changelog automation:** cocogitto (`cog.toml` + `scripts/changelog_template.md`) generates
  release sections from Conventional Commits; historical entries below are preserved verbatim.

### Docs
- README: removed the About the Author / registries / publications block; added the LineFault logo
  (`assets/logo.png`); replaced the dead crates.io badge (the crate is not published) with a GitHub
  Release badge; pinned the `cargo-dylint` install command.
- CONTRIBUTING: pinned the tool install command and documented the Conventional Commits convention.
- v0.6.5 is a toolchain/hygiene release, so the v0.6.4 validation table still applies unchanged.

## [0.6.4] - 2026-09-05
### Theme: enum variant usage isolation (false LF200) + CAS failure-ordering coverage
Two P1 findings from the v0.6.3 review (`plan/findings_v0.6.3_gstack_review.md`), plus a
tooling/CI hygiene batch. The LF200 fix is the last known genuine false-positive class: on enums,
every variant's field-N collapsed into one usage bucket, so a never-touched variant borrowed a hot
sibling's access counts.

### Fixed
- **[LF200] Enum cross-variant field-usage contamination:** `extract_struct_field_access`
  (`src/mir_usage.rs`) ignored `ProjectionElem::Downcast` — enum access `((*_1) as VariantX).0`
  recorded a bare field index with no variant, so `StructUsageReport.field_stats` (one map per
  `def_id`) merged all variants together. A cold variant therefore read a hot variant's
  `usage_score` and emitted `LF200` with borrowed evidence. Field stats are now keyed by
  `FieldKey = (Option<u32>, usize)` = `(variant_idx, field_idx)` (`None` = struct, no Downcast),
  `compute_usage_score` takes the variant to filter on, and `StructRiskInfo` carries `variant_idx`.
  Struct paths are unaffected by construction (their key is always `(None, idx)`).
  - Behavioural consequence: a cold variant's `usage_score` drops to 0, so the v0.6.2 zero-usage
    gate reroutes it to **`LF201 [Structural-only]`** — nothing is silenced, the label is just
    honest. Genuinely-accessed variants keep `LF200` with their own (smaller, correct) counts:
    `enum_multi_variant`'s two variants go from a contaminated `usage=4` to `usage=2` each.

### Added
- **CAS failure-ordering `SeqCst` detection (extends v0.5.0 M5):** `src/memory_ordering.rs`
  inspected only `args[n-2]` (the success ordering) on `compare_exchange`/`compare_exchange_weak`,
  which v0.5.0 documented as a deliberate scope limit. Both orderings are now checked
  independently via a new `CasOrderingKind` (`Simple` / `CasSuccess` / `CasFailure`); success
  suggests `AcqRel`, failure suggests `Acquire` (a failure ordering is the ordering of the observed
  *load* and can only be `SeqCst`/`Acquire`/`Relaxed` — never `Release`/`AcqRel`). Emitted as
  `LF100` at `Heuristic` confidence, capped by `barrier_protocol` like the existing branches.
  - `success = SeqCst, failure = SeqCst` produces **two** warnings, each with its own token-span
    suggestion — intentional, and consistent with the per-token M6 auto-fix design.

### Infrastructure
- **Verification harness** (`scripts/run_verification.sh`): each panel crate's short SHA is now
  recorded in the reports (`local` for non-git panel dirs), making the README validation numbers
  reproducible after a panel `git pull`; the markdown report's `## Per-crate detail` heading is
  actually filled (per-crate blocks previously went only to the `.txt`, while the README links the
  `.md`); `set -o pipefail`; empty-string fallbacks for the git metadata (`set -u` catches unset,
  not empty, and an empty hash produced a malformed report filename); a startup warning when
  `grep -P` is unavailable, which had been silently zeroing the unique-struct counts; and `CRATES`
  is overridable from the environment for subset runs.
- **CI** (`.github/workflows/ci.yml`): top-level `permissions: contents: read`;
  `cargo-dylint`/`dylint-link` pinned to `6.0.1` to match the `dylint_linting` dependency (an
  unpinned `7.x` would have broken CI non-reproducibly on unrelated PRs); `actions/checkout` and
  `actions/cache` bumped to `@v4`.
- **Hygiene:** `.gitignore` now covers `scripts/*.log` (the root-anchored `/*.txt` never did), and
  the superseded `verification_v0.6.3_efe8c60.txt` report was removed so only one v0.6.3 report
  remains in-repo.

### Notes
- **Verified:** 28 UI + 1 unit test green. New fixtures `enum_variant_usage_isolation`
  (hot variant → `LF200`, cold variant → `LF201`) and `cas_failure_seqcst` (`Relaxed/SeqCst` → 1
  warning, `SeqCst/SeqCst` → 2, `SeqCst/Relaxed` → 1). Re-blessed: `enum_multi_variant.stderr`
  (de-contaminated usage counts, both variants still `LF200`) and `cas_refcount.stderr`
  (span shift only, from the updated file header — failure orderings there are `Relaxed`, so no
  new warnings).
- **External panel (cold run, 9 crates, `warp` excluded — it needs ~10 min alone):** 9/9 PASS,
  **0 panics/ICE**; 335 warnings / `LF200` 17 / `LF201` 40 / `LF10x` 186. Two things worth reading
  off it: (1) **every re-run crate reported the same `LF200`/`LF201` counts as v0.6.3** — F-A shifted
  nothing on the panel, because none of these crates has the hot/cold-variant pattern; the fix is
  pinned by the UI fixture, not by panel counts. (2) **`LF10x` rose by 19, all of it F-B** — tokio
  54→69 and crossbeam 102→106, matching exactly the 15 and 4 failure-ordering diagnostics found in
  their output, so `SeqCst` failure orderings do occur in production code.

## [0.6.3] - 2026-07-04
### Theme: verification harness correctness — accurate per-lint counts, self-identifying reports
Tooling-only release (no lint-logic changes). The external-crate verification script
(`scripts/run_verification.sh`) was over-counting per-lint hits and produced ambiguously-named
reports.

### Fixed
- **Per-lint counts were inflated by cross-referencing lint messages:** counting used a bare
  `grep -c "LF200"`, but lint *messages* mention other codes (an `LF201` message reads "…LF200
  requires an observed usage signal…", plus repeated help/note lines). Counting now matches only the
  anchored diagnostic **header** `^warning: \[LFxxx\]`, so each finding is counted exactly once.
  Example: crossbeam `LF200` went from a reported 17 to the correct **3**.

### Added
- **De-duplicated unique-struct counts** alongside raw header counts, surfacing cargo's per-target
  re-lint duplication (e.g. a suite showing `LF201: 8 (unique structs: 2)`).
- **Self-identifying report filenames:** reports are written as
  `verification_v<version>_<githash>.txt` (version from `Cargo.toml`, never hardcoded), with a stable
  `verification_latest.txt` symlink pointing at the newest run.
- **Markdown report output:** the harness now also emits `verification_v<version>_<githash>.md`
  (+ a `verification_latest.md` symlink) with a per-crate detail section, a summary table, and
  aggregate totals — the source the README validation table is regenerated from.
- **Explicit pass/fail per crate:** a crate passes on zero panics/ICE *and* an expected exit code
  (torture suites deny-lint and are expected to exit 1; all others exit 0). Terminal output is
  colorized; report files stay plain.

### Changed
- Version banner is now read from `Cargo.toml` instead of a hardcoded string.
- Build failures now abort the run (`cargo build` guard) so stale binaries can't produce a report.
- **README "Real-World Validation" table regenerated** from a fresh 10-crate run on this branch
  (`ee3484b`): now splits false-sharing into `LF200 / LF201`, adds `parking_lot` + `rayon`, splits
  the torture suite into `torture_test` / `torture_tests`, and drops the stale v0.5.0 counts.
  Totals: **10/10 pass, 369 warns, 23 LF200, 52 LF201, 182 LF10x, 0 ICE**.

## [0.6.2] - 2026-07-04
### Theme: LF200 false-positive reduction — usage-gated LF200, honest zero-usage → LF201 (Cause A)
LF200 is documented as **usage-aware**, but it was firing at `VERY_HIGH` on structs with **zero
observed intra-crate access**. Two interacting facts caused this: (1) the confidence math carries a
`+20` `Possible` bonus for every risky struct plus a 25–100 structural score, so `raw ≥ 52.5 = HIGH`
even at usage 0; and (2) with the default `min_confidence = LOW`, the `confidence >= min` branch
always won, leaving the `usage_score == 0` suppression that sat *behind* it as dead code. This is the
second of two focused patch releases addressing the LF200 false-positive profile (v0.6.1 was Cause B,
blocking locks). Partially reverts the v0.4.1 "uncapped global severity" intent — deliberately, in
favor of honest labeling.

### Fixed
- **[Cause A] LF200 is now usage-gated; zero-usage structural risk is reported as LF201:** the
  zero-usage check is hoisted **ahead** of the `confidence >= min` gate. A plain struct (no confirmed
  LF202/LF203 cross-thread evidence, not const-generic, not `thread_local!`) with `usage_score == 0`
  now emits the low-confidence **`LF201 [Structural-only]`** hint instead of `LF200 [VERY_HIGH]`.
  `LF201` is `Warn`, so structural-only risk is **still surfaced** — just honestly labeled, with a
  note that downstream-crate usage is invisible to intra-crate MIR analysis. The previously-dead
  `usage_score == 0` suppression branch is removed.

### Changed
- **LF200 / LF201 doc comments corrected:** the LF200 declaration now states it is usage-gated
  (observed `usage_score > 0` required) and the default `min_confidence` is `LOW` — the old LF201
  comment incorrectly claimed suppression "via `min_confidence = MEDIUM`" (the real default is `LOW`).
- **Const-generic `LF204` is unchanged:** const-generic estimates are structural by nature (the array
  length is unknown) and remain exempt from the usage gate.

### Notes / trade-off
- Reclassification only — nothing is silenced. Across the external corpus LF200 counts drop to
  genuinely-accessed clusters and an equal number of `LF201 [Structural-only]` hints appear. A
  cross-crate type that is genuinely hot *downstream* but has 0 *intra-crate* usage demotes to LF201
  (acceptable: it was never provable here, and LF201 stays visible).
- **Verified:** 26 UI + 1 unit green (new fixtures `zero_usage_structural` → LF201,
  `hot_usage_still_lf200` → LF200; `lf200_usage_scoring` + `mir_spike` re-blessed — zero-usage structs
  flip LF200→LF201, all usage>0 structs unchanged); `autofix_testbed` 23/23; 0 ICE across
  crossbeam (LF200 10→3, +7 LF201), tokio (LF200 10, +17 LF201), rayon (3, +2), dashmap/hashbrown (0).

## [0.6.1] - 2026-07-04
### Theme: LF200 false-positive reduction — blocking locks are not lock-free primitives (Cause B)
LF200 targets **lock-free** false sharing: atomics hammered from multiple threads that happen to
share a cache line. But `Mutex`, `RwLock`, and `Condvar` are `Sync`, so the existing `!Sync`
(`NeverShareable`) filter never excluded them — they were counted as false-sharing primitives. On
lock-based code (`crossbeam` `parker::Inner` / `wait_group::Inner`, `parking_lot` internals) a struct
with a *single* real atomic plus a lock/condvar read as a 2–3 primitive cluster and emitted a
`VERY_HIGH` LF200 false positive. This is the first of two focused patch releases addressing the
LF200 false-positive profile documented in the v0.6.0 real-crate stress test.

### Fixed
- **[Cause B] Blocking locks no longer counted as false-sharing primitives:** a new
  `ConcurrencyClass::BlockingSync` classifies `std::sync::{Mutex,RwLock,Condvar}`,
  `parking_lot::{Mutex,RwLock,Condvar,FairMutex,ReentrantMutex}`, and `spin::{Mutex,RwLock}` via a
  curated path list (mirroring the existing `InitOnceSync` list), and is filtered out of
  `valid_primitives` in both the struct and enum LF200/LF201 paths. A struct whose only lock-free
  atomic is a single field now falls below the `>= 2` co-location gate and no longer emits LF200.
  Genuine multi-atomic clusters that merely also contain a lock still fire (the lock is ignored, not
  the whole struct).

### Notes / trade-off
- LineFault's remit is **lock-free** false sharing; the lock-word-vs-atomic concern remains reachable
  via the **opt-in** `LINEFAULT_GUARDED_DATA` lint, so nothing is lost — the concern just moves to
  where it belongs. The lower-confidence generic `LINEFAULT` structural-clustering heuristic is
  intentionally **out of scope** here and still lists locks in its cluster hint.
- **Verified:** 24 UI + 1 unit green (new fixtures `lock_not_primitive`, `two_atomics_with_lock`;
  `mutex_protected` re-blessed — LF200 dropped, legacy heuristic + LF100 unchanged); `autofix_testbed`
  23/23; `crossbeam` LF200 12→10 (`parker`/`wait_group` gone, all genuine atomic clusters retained),
  0 ICE; `parking_lot` 0 warnings, 0 ICE.
- OUT OF SCOPE (tracked for v0.6.2): the usage-aware LF200 firing at usage=0 (dead zero-usage
  suppression under default `min_confidence=LOW`).

## [0.6.0] - 2026-07-04
### Theme: Auto-Fixer — false-sharing padding remedy (review-only) + ordering fix tests + fixpoint
v0.5.0's M6 laid the `span_suggestion` groundwork; this release completes the auto-fixer story. The
memory-ordering fixes (LF100/101) are `MachineApplicable` and genuinely auto-apply under `cargo fix`
— now backed by real `run-rustfix` `.fixed` tests. The false-sharing fixes (LF200–204) ship as
`crossbeam_utils::CachePadded<T>` field suggestions tagged **`MaybeIncorrect`** — surfaced in the
diagnostic for review but **never auto-applied**, because wrapping a field also requires updating
every construction site and adding a dependency (a multi-site edit that must be reviewed, not blindly
applied). A layout-based fixpoint guard ensures an already-padded struct no longer re-lints. 22 UI +
1 unit green; a standalone `autofix_testbed` (23 checks) proves the padding loop end-to-end including
a ~5–6× false-sharing benchmark.

### Added
- **[A3/A4] False-sharing padding suggestion (`CachePadded`, review-only):** LF200/LF202/LF203 now
  attach a `span_suggestion` on the lowest-offset hot field's *type*, rewriting `T` →
  `crossbeam_utils::CachePadded<T>`, tagged `Applicability::MaybeIncorrect`. `cargo fix` never
  applies it (only `MachineApplicable` is auto-applied), so user code is never silently edited; the
  suggestion plus two notes (update construction sites to `CachePadded::new(..)`, add `crossbeam-utils`)
  guide a reviewed fix. `#[repr(align(N))]` is deliberately **not** suggested for intra-struct
  clusters — it only moves the struct start, not sibling fields onto separate lines; the help text
  now says so. (New helper `utils::cache_padded_fix`; guards non-local / non-struct / macro-span /
  already-`CachePadded`.)
- **[A6] `run-rustfix` `.fixed` tests for the ordering auto-fix:** new fixtures prove the
  `MachineApplicable` ordering path end-to-end — apply → recompile → no diagnostic remains:
  `tests/ui/fix_ordering.rs` (LF101 discarded RMW → `Relaxed`), `fix_ordering_mutex.rs` (LF100
  mutex-live → `Relaxed`), `fix_ordering_sync.rs` (LF100 store-before-spawn → `Release`,
  load-after-join → `Acquire`). Each is kept free of fences / distinct-atomic store-load so
  `has_seqcst_barrier_protocol` does not cap it to `HEURISTIC`.

### Fixed
- **[F4] Padding fixpoint — a `CachePadded`-wrapped field no longer re-lints:** the LF200/202/203
  gate counted every concurrent primitive, so a field already wrapped in `CachePadded<T>` still
  counted toward the `>= 2` co-located cluster and the lint re-fired on already-fixed code (the
  suggested fix did not converge). Fields that are cache-line **sized AND aligned**
  (`layout.align.abi >= cache_line && layout.size >= cache_line`) are now excluded from the
  co-location set — a field owning whole line(s) cannot false-share with siblings. The guard is
  **layout-based**, so any correct padding wrapper converges, not only the `CachePadded` type name.
- **[F3b] Clustering help text no longer contradicts the field fix:** the generic
  `LINEFAULT`/`LINEFAULT_GUARDED_DATA` clustering hint still advised `#[repr(align(N))]` on the
  struct while LF200–204 (on the same struct) advised `CachePadded`. Both now lead with the
  `CachePadded` remedy; the genuine whole-struct / array-sharding case (`LINEFAULT_ARRAY_SHARDING`)
  keeps `#[repr(align)]`, which is correct there.

### Notes
- **No `MachineApplicable` padding fix ships** — none is correct for intra-struct false sharing, so
  the padding remedy is deliberately review-only. The ordering fixes remain the only auto-applied
  ones, and remain a **syntactic** heuristic: review the diff (see the `cargo fix` caveat in the
  README). Real-crate re-run (crossbeam, dashmap) stays crash-free (0 ICE/OOM).

## [0.5.4] - 2026-07-03
### Theme: LF203 scoped capture — fire on disjoint field captures (RFC 2229)
v0.5.3 revived LF203, but its fix (and fixture) only covered scoped closures that capture the
**whole struct** — e.g. a method call `stats.tick()` on `&stats`. When the scoped closure instead
touches **individual fields** (`shared.reads.fetch_add(..)`), Rust edition ≥ 2021 **RFC 2229
disjoint closure captures** make the outer `thread::scope` closure capture `&shared.reads` and
`&shared.writes` *separately* (each `&AtomicU64`) — the owning struct never appears in the closure's
`upvar_tys()`, so LF203 silently fell through to LF200 again. The v0.5.3 fixture used a method call
and therefore masked this (the more common) form. Found post-merge via an honest hand-written test;
full analysis in `plan/spike_lf203_disjoint_capture.md`.

### Fixed
- **[LF203] Scoped capture now fires on disjoint field captures:** In addition to the existing
  `upvar_tys()` scan, the scoped-thread extraction now walks the closure's capture *places*
  (`tcx.closure_captures`) and resolves each place's `base_ty` (the root captured local) back to the
  owning struct. A `Field` projection (`shared.reads`) therefore still traces to `Shared`, keying
  `scoped_ref_site` on the risky struct's `DefId` rather than the bare field type. Whole-struct
  captures are unaffected (`base_ty` already names the struct), and recording an extra non-risky base
  is a no-op since emission only consults `risky_structs`. External re-run (crossbeam) shows no
  false-positive blowup (still 0 LF203 — its scope closures capture non-clustered plumbing types).
  (New fixture: `tests/ui/scoped_field_capture.rs` → LF203 on field-access capture; the method-call
  form `tests/ui/scoped_capture.rs` continues to pass. 19 UI tests green.)

## [0.5.3] - 2026-07-03
### Theme: "Cross-thread evidence detection" — revive dead LF202 Arc+spawn (F8) and LF203 scoped (F9)
Two of the engine's headline "confirmed cross-thread sharing" lints were silently dead on this
toolchain: `Arc::clone` + `thread::spawn` and `thread::scope` captures fell through to the weaker
structural LF200 instead of firing LF202/LF203. Both were false-negatives rooted in how the code
lowers in `optimized_mir` (spike: `plan/spike_f8_f9_root_cause.md`). This release revives both with
small, detection-only fixes. Behavioral change is real-world: Arc-shared and scoped-thread risky
structs now correctly surface as confirmed cross-thread. All 18 UI tests green.

### Fixed
- **[F8] LF202 "Arc + spawn" now fires on the common Arc-clone idiom:** On this toolchain both
  `Arc::clone(&x)` and `x.clone()` lower to the **trait** method `std::clone::Clone::clone` with
  `Self = Arc<T>` in `generic_args[0]`. `is_arc_clone` failed both its checks — the inherent-path
  string never matched, and `impl_container()` returns `None` for a trait method, so the robust
  branch bailed. `clone_site` was never recorded and the LF202 Arc+spawn gate never tripped. The
  detector now also accepts the `clone` call when `generic_args[0]` is an `Arc` ADT (detection-only;
  extraction is unchanged because `peel_transparent_wrappers` already strips the `Arc` layer, so the
  inherent and trait forms converge to the same inner type). (New fixture: `tests/ui/arc_spawn.rs`
  → LF202; existing `tests/ui/false_shared_and_ordering.rs` correctly upgraded LF200 → LF202.)
- **[F9] LF203 "scoped reference capture" now fires across all opt levels:** The detector anchored on
  the inner `Scope::spawn`, which the MIR inliner removes from `optimized_mir` in optimized builds
  (opt-level dependent — it survives at debug/L2 but is inlined out at `-O`/L3+). No single inner
  anchor works in both modes. The detector now anchors on the **outer** `std::thread::scope` call
  (plus `crossbeam(_utils)::thread::scope` and `rayon::scope`), which survives at every opt level;
  by capture propagation the risky struct already sits in the outer closure's upvars, so the existing
  upvar extraction is reused unchanged. Old inner-`Scope::spawn` matches are retained (harmless).
  (New fixture: `tests/ui/scoped_capture.rs` → LF203.)

  > **Heuristic caveat:** anchoring on the outer `scope` flags any risky struct captured into the
  > scope closure, even if it is not actually moved into a spawned thread. Accepted for v0.5.3 — a
  > targeted re-run on crossbeam and rayon (both scope-heavy) produced **zero** spurious LF203, so the
  > false-positive risk did not materialize. An inner-spawn requirement would reintroduce opt-level
  > fragility, so it is deliberately avoided.

## [0.5.2] - 2026-07-03
### Theme: "Scoring consistency" — enum/struct structural-score unify + read-score truncation decision
A geometry-focused follow-up to v0.5.1. Two audit findings on the structural scoring path: the
enum-variant score diverged from the struct score, and the integer truncation in the per-field
usage score was undocumented. Behavioral change is confined to aligned enums (LF200/LF201 on
`#[repr(align(N))]` enums with a wide field span now score by the span-ladder, not a flat 100);
F4 is a documentation-only decision with no behavioral change. All 16 UI tests green.

### Changed
- **[F3] Enum structural score now matches the struct span-ladder:** The enum-variant path had an
  extra leading `if struct_align >= cache_line_size { 100 }` shortcut that the struct path did not.
  That shortcut was a leftover contradicting v0.4.3's "alignment decouple" (which removed the
  aligned-struct `+100` inflation from the struct path but missed the enum branch). An aligned enum
  whose concurrent atomics are actually *far apart* (wide span, low real false-sharing risk) was
  still scored a maximal `100`. The enum path now uses the same plain span-ladder as the struct
  path, so structural score reflects actual field span regardless of container alignment.
  (New regression fixture: `tests/ui/enum_aligned_span.rs` — a `#[repr(C, align(128))]` enum with
  ~120-byte span now scores `structural=45` instead of the buggy `120`.)

### Documented
- **[F4] Per-field read-score truncation-to-0 is intentional (keep-as-is):** `compute_field_score`
  casts `(base * loop_factor * discount)` to `u64`, flooring any sub-1.0 score to `0`. A read-only
  field accessed < 10 times outside any loop (`base = reads * 0.1 < 1.0`) therefore scores `0`.
  This is a second, deliberate floor on top of the `0.1x` read-discount — cold read-only access is
  low-signal on x86 TSO, and the loop factor rescues hot read-only fields. Documented in-code as an
  intentional design floor (no behavioral change); a future f64/round-based fix is deferred as it
  interacts with the v0.5.1 F2 `usage_score == 0` suppression path.

## [0.5.1] - 2026-07-03
### Theme: "Confidence honesty" — false-sharing engine (LF202/LF203) confidence + suppression fixes
A follow-through on v0.5.0's honesty pass, now applied to the **false-sharing** engine. v0.5.0
removed the hardcoded `HIGH` confidence from the memory-ordering lint, but the same overclaim
survived in LF202/LF203. This release makes those two lints report their *computed* confidence,
fixes a dead suppression branch that leaked zero-usage structural noise as LF201, and clears
scratch files from the repo root. Behavioral change is confined to the LF202/LF203 note text;
all 15 UI tests re-blessed and green.

### Changed
- **[F1] LF202/LF203 report computed confidence instead of hardcoded `HIGH`:** All three
  confirmed-sharing branches (Arc + spawn, channel send, scoped reference capture) previously
  stamped `[Confidence: HIGH]` regardless of the calibrated score. They now emit the engine's
  computed `ConfidenceLevel` (`LOW`/`MEDIUM`/`HIGH`/`VERY_HIGH`) plus a `confidence raw=…,
  structural=…, usage=…` note — the same vocabulary LF200/LF204 use. The `[Thread-Sharing:
  Confirmed (…)]` tag is retained, since that evidence genuinely *is* confirmed; only the invented
  confidence label is corrected. (Fixture: `tests/ui/channel_test.rs` re-blessed → `VERY_HIGH`.)

### Fixed
- **[F2] Dead suppression branch leaked zero-usage structural noise:** The final `else` guard
  `usage_score == 0 && sharing == None` never triggered — a risky struct is always non-Freeze, so
  `detect_sharing_evidence` always returns `Possible`, never `None`. Zero-usage risky structs
  therefore fell through and emitted a low-value LF201 hint. The guard is now `usage_score == 0`
  alone (confirmed cross-thread evidence is handled earlier via LF202/203, so anything reaching
  here has none). `detect_sharing_evidence` and the unreachable `SharingEvidence::Confirmed => 50`
  bonus arm are now documented to prevent future double-counting against LF202/203.

### Removed
- **[F5] Scratch-file cleanup:** Deleted `err.txt`, `test_err.txt`, `test_compile.rs`,
  `test_impls.rs`, `test_vis.rs` from the crate root (no build references). Added `/*.txt` and
  `/test_*.rs` to `.gitignore` to keep the root clean going forward.

## [0.5.0] - 2026-07-01
### Theme: "Prove, Don't Guess" — Memory-Ordering Optimizer honesty pass
The `LINEFAULT_MEMORY_ORDERING` lint previously stamped every downgrade suggestion with a hardcoded `HIGH`/`MEDIUM` confidence, overclaiming a "MIR happens-before proof" it did not actually perform. This release recalibrates every claim to what the analysis can genuinely support, adds a guard against unsound downgrades, extends coverage to CAS, and lays the machine-applicable-fix groundwork for the v0.6.0 auto-fixer. All 15 UI tests re-blessed and green.

### Added
- **[M2] Dangerous-pattern guard (`has_seqcst_barrier_protocol`):** Walks the enclosing function body to detect store-load / SeqCst-fence protocols (seqlock, Dekker, IRIW). When present, the downgrade suggestion is capped at `HEURISTIC` and carries an explicit **"SeqCst may be REQUIRED here. Do NOT downgrade without review"** note. Sound over-approximation — a missed optimization is preferred over an unsound suggestion. (Fixtures: `tests/ui/dekker.rs`.)
- **[M5] CAS support:** `compare_exchange` and `compare_exchange_weak` are now analyzed. A SeqCst *success* ordering is flagged with an `Ordering::AcqRel` suggestion at `HEURISTIC` confidence (AcqRel typically suffices unless a cross-atomic total order is required). (Fixture: `tests/ui/cas_refcount.rs`.)
- **[M6] `SuggestedFix` groundwork for v0.6.0 auto-fixer:** Every ordering diagnostic now emits a `span_suggestion` over the exact ordering token (`help: replace with Ordering::…`), handling both bare (`SeqCst`) and qualified (`Ordering::SeqCst`) paths. Applicability is derived from confidence — `LIKELY` → `MachineApplicable`, `HEURISTIC` → `MaybeIncorrect` — so `rustfix` will only auto-apply the provably-safe cases. Added `extern crate rustc_errors;` for `Applicability`.
- **New UI fixtures:** `dekker`, `cas_refcount`, `mutex_protected`, `sync_ordered`, `ordering_clean` — covering the M2/M3/M4/M5 paths plus a clean-code no-warning baseline.

### Changed
- **[M1] Confidence recalibration (`enum Confidence { Proven, Likely, Heuristic }`):** Removed all hardcoded `HIGH` labels from the ordering lint. Signals are now rated honestly:
  - LF101 discarded-counter → `LIKELY` (genuinely strong signal)
  - Mutex-guard scope → `LIKELY` (guard liveness proven within scope)
  - External-sync happens-before → `LIKELY` (store-before-spawn / load-after-join)
  - Plain load/store & fence (LF102) default → `HEURISTIC`
  - `Proven` is reserved and intentionally never emitted in v0.5.0 — it awaits a true MIR happens-before proof.
- **[M3] Mutex-guard liveness link:** A downgrade to `Relaxed` under a held `Mutex`/`RwLock` guard is now conditioned on the guard's scope actually covering the atomic access, and labeled `LIKELY — a lock guard is live`. (Fixture: `tests/ui/mutex_protected.rs`.)
- **[M4] Happens-before synchronization evidence:** Loads/stores adjacent to a spawn/send (store-before) or join/recv (load-after) are recognized as ordered by that synchronization edge and downgraded at `LIKELY` confidence. (Fixture: `tests/ui/sync_ordered.rs`.)
- **Robustness:** Closure bodies inside an analyzed function now resolve types via per-owner `tcx.typeck(owner)` instead of the outer body's `typeck_results()`, avoiding a wrong-owner ICE on `expr_ty_adjusted`.

## [0.4.6] - 2026-07-01
### Fixed
- **[I1] Compiler-crash landmine removed:** Deleted the three `panic!("DEBUG Mega: …")` scaffolds in `check_item` (gated on a `"Mega"` substring). Since `check_item` is not wrapped in `catch_unwind`, any user crate containing a `"Mega"` struct that hit a skip/`layout_of`-fail path would have triggered a **rustc ICE**. Now the paths early-`return` cleanly.
- **[I2] Multi-variant enum warnings no longer lost:** `risky_structs` changed from `HashMap<DefId, StructRiskInfo>` to `HashMap<DefId, Vec<StructRiskInfo>>`. Previously each enum variant `insert`ed under the enum's `DefId`, overwriting the prior variant, so an enum with several risky variants only reported the **last** one. All risky variants are now retained and emitted. (Regression test: `tests/ui/enum_multi_variant.rs`.)
- **[I7] `config::load()` walk-up quirk:** File discovery now keys on the **existence** of `linefault.toml`, not on `min_confidence != default`. A config that only set `max_nesting_depth` (leaving `min_confidence = "LOW"`) was previously walked past and ignored.

### Changed
- **[I3] Removed O(n²) `ptr::eq` reverse-lookup:** `check_crate_post` now flattens `(def_id, info)` directly from the map, eliminating the fragile per-item `iter().find(ptr::eq).unwrap()` scan.
- **[I4] Dead-code cleanup:** Removed the unused `field_indices`/`prim_indices` blocks left in the struct and enum branches after the v0.4.5 scoring move to `check_crate_post` (fixes `unused variable` warnings).
- **[I5] Confidence thresholds made inclusive:** `compute_confidence` now uses `>=` (`[0,25) LOW, [25,50) MEDIUM, [50,75) HIGH, [75,∞) VERY_HIGH`) so the boundary semantics match the doc comment; exactly `75.0` is now VERY_HIGH.
- **[I6] Heuristic detectors documented:** Added toolchain-bump warnings above the `def_path_str`-based detectors (`is_thread_spawn`, `is_scoped_spawn`, `is_channel_send`, `is_thread_local_with`, `is_arc_clone`) and a re-verification checklist in `brain/06_config_and_testing.md`.

## [0.4.5] - 2026-07-01
### Fixed
- **Wrapper & Trait Blindness:** Refactored the usage engine (`analyze_struct_usage_from_methods`) and deferred usage scoring to `check_crate_post`. The engine now accurately calculates MIR usage across inherent, trait, and wrapper methods (Two-Phase Cross-Body Accumulation).
- **OOM / Memory Exhaustion Fix:** Changed `wrapper_graph` from `Vec` to `HashSet`, preventing severe memory leaks and OOM crashes during the traversal of massive crates like `warp`.

## [0.4.4] - 2026-06-29
### Added
- **Known Limitations (Wrapper-Blindness):** Documented that LF200's usage engine currently operates with intra-procedural scope, scanning only inherent implementations of warned structs. Accesses routed through wrappers (e.g., `Lock<T>`, `Arc<Hook>`) are currently missed, causing `accessed 0 times` artifacts. This forms the roadmap for v0.5.0 (Two-Phase Cross-Body Accumulation).

### Fixed
- **Single Concurrent Field False Positive:** Added a strict gate (`valid_primitives.len() >= 2`) to ensure structs with only a single concurrent primitive (e.g., `dashmap` locks) no longer trigger structural `LF200` warnings.
- **Universal Sync Trait Filtering:** Replaced brittle hardcoded path checks with native compiler trait evaluation (`clippy_utils::ty::implements_trait(..., sync_trait)`). `!Sync` types (`Cell`, `UnsafeCell`, `Rc`) are now universally ignored as primitives, successfully resolving false positives in `parking_lot`.
- **Accurate Span Calculation:** Structural risk scores are now calculated strictly using the `max - min` offset difference of clustered primitives, rather than penalizing the entire struct size.

### Changed
- **Stale Comment Cleanup:** Removed an outdated comment in `src/mir_usage.rs` that incorrectly stated the `hir_body_owners()` ICE fix and cross-thread detection was deferred. These features were successfully stabilized in v0.4.0.

## [0.4.3] - 2026-06-28
### Added
- **Soundness Lint Promotion:** The `linefault_packed_atomic` lint (preventing `#[repr(packed)]` structs with Atomics) is now fully validated as a critical `deny`-by-default guard against hardware undefined behavior.

### Changed
- **Decoupled Structural Scoring:** Removed the hardcoded artificial +100 risk multiplier for structs using `#[repr(align(N))]`. Structural false-sharing risk is now scored exclusively on field spans and usage patterns, treating alignment as pure metadata rather than inflating scores.
- **Const Generics Analysis:** Fixed generic parameter substitutions to properly handle const generic variables (e.g. `Bucket<const N: usize>`), ensuring these structs are natively analyzed for structural cache-line risks instead of being skipped.

### Fixed
- **Diagnostic Tooling Stability:** Patched the `run_verification.sh` validation scripts. Eliminated non-deterministic warning counts caused by a race condition where `deny`-level errors aborted other crates during parallel `cargo dylint` execution.

## [0.4.2] - 2026-06-27
### Added
- **Channel Sharing Detection (LF202):** The MIR analysis engine now natively detects cross-thread struct sharing via channels (`mpsc::Sender`, `crossbeam_channel`, `flume`, `tokio::sync`). Structs structurally flagged as risky are now securely upgraded to CRITICAL (`LF202`) if they are verifiably sent across a thread boundary via `tx.send(data)`.
- **Thread-Local Suppression:** Implemented `is_thread_local_with` heuristics to detect when a struct is instantiated within a `thread_local!` macro or work-stealing scheduler state. Such structs are definitively localized to a single thread, bypassing false-sharing risks, and are now automatically downgraded from `LF200` to `LF201`.
- **Unified Wrapper Peeling:** Introduced a centralized `utils::peel_transparent_wrappers` utility to traverse standard Rust transparency boundaries (`Arc`, `Box`, `Rc`, `Option`, `Cell`, `RefCell`). This logic guarantees synchronized type peeling across both the structural AST crawler and the MIR usage engine.

### Changed
- **LF201 Lint Level:** Promoted the default lint level of `LINEFAULT_LF201` (low-confidence structural hint) from `Allow` to `Warn`, granting developers visibility into suppressed Thread-Local warnings and structurally-risky-but-unused structs without noise filtering.

## [0.4.1] - 2026-06-26
### Added
- **Sync-Aware Concurrency Classification**: Implemented exact-path struct field classification to differentiate between `NeverShareable` (e.g. `Cell`, `RefCell`, `Rc`) and `InitOnceSync` (e.g. `OnceLock`, `LazyLock`) types.
- **Recursive Structure Evaluation**: `InitOnceSync` classification recursively evaluates nested fields, properly assigning a 0.5x discount to the final raw score of outer structs (e.g., UI elements wrapping `OnceLock`) that primarily follow a write-once/read-many pattern.

### Changed
- **Read/Write Sensitivity Scaling**: MIR analysis now granularly separates reads (loads/immutables) from writes (stores/mutating usages/atomic rmw). Reads receive a 0.1x weight multiplier (as they keep cache lines shared in x86 TSO architectures without invalidation) while writes are weighed at 1.0x. This heavily suppresses false positives in structures with intense read traffic but minimal write traffic.
- **Uncapped Global Severity Boundaries**: Removed the artificial severity cap that previously restricted structs with 0 local (intra-crate) usages to `MEDIUM` confidence. Structs with high structural risk but no local usages (e.g., cross-crate types like `server::Connection`) will now properly escalate to `HIGH` or `VERY_HIGH` based strictly on mathematical severity bounds.

## [0.4.0] - 2026-06-25
### Added
- **ICE-Free MIR Traversal Architecture (Phase 2):** Eliminated the `hir_body_owners()` incremental compilation ICE. LineFault now natively hooks into `rustc_lint::LateLintPass::check_body` to safely inspect `tcx.optimized_mir()` in the correct query-safe order.
- **Constant/Static Evaluation Bypass:** Implemented a `DefKind` filter to safely skip `optimized_mir` calls on `const` and `static` items, bypassing a known rustc compiler crash (`do not use optimized_mir for constants`).
- **Cross-Thread Data Flow Analysis (Phase 3):** LineFault now performs interprocedural evidence collection within the crate to definitively prove if a struct is moved across thread boundaries.
  - **Arc::clone Tracking:** Detects `Arc::clone<T>` operations and securely extracts the inner target type `T` using `tcx.opt_associated_item`.
  - **Thread Boundary Detection:** Scans closures passed into `std::thread::spawn`, `tokio::spawn`, `tokio::task::spawn_blocking`, and `rayon::spawn` to see if an `Arc` containing the struct is moved into the thread.
  - **Scoped Thread Capture:** Detects `std::thread::scope`, `crossbeam_utils::thread::Scope`, and `rayon::Scope` spawns, tracing raw reference (`&T`) and lock-wrapped captures moved across threads without an `Arc`.
- **Configurable Engine Safety (Phase 5):** 
  - `max_nesting_depth` is now configurable in `linefault.toml` (default 10) to prevent stack overflows on recursive structs.
  - Added visual diagnostic notes warning the user transparently when the analysis is truncated due to hitting the max nesting limit.
- **Confirmed Evidence Warnings (LF202 / LF203):** 
  - `[LF202]` (CRITICAL): Emitted when structural false sharing risk is definitively confirmed via `Arc::clone` AND unbounded thread movement. Overrides structural thresholds.
  - `[LF203]` (HIGH): Emitted when structural false sharing risk is confirmed via scoped thread reference capture. Overrides structural thresholds.
- **Trait-Aware Generic Type Resolution (Phase 4):** Replaced the blanket `[u8; 128]` dummy substitution with a predicate-aware sizing strategy using `tcx.predicates_of()`.
  - **Copy-bound types** (`T: Copy`): Substituted with 8-byte dummy (small primitive estimate). Confidence tag: `EstimateCopyBound`.
  - **Send/Sync-bound types** (`T: Send` or `T: Sync`): Substituted with 128-byte dummy (pessimistic cache-line estimate). Confidence tag: `EstimateSendSync`.
  - **Unbounded types**: Substituted with 128-byte dummy (maximum pessimism). Confidence tag: `EstimateUnbounded`.
- **Const Generic Safety (Phase 4):** Integrated `tcx.const_param_default()` to resolve const generic parameters with their declared defaults. For const generics without defaults, a safe fallback of `N=1` is injected via `ty::Const::from_target_usize()` to prevent monomorphization layout panics. Structs like `[AtomicUsize; N]` are now fully analyzed instead of being skipped.
- **Dynamic Type Confidence Labels:** Warning messages now display granular confidence tags (`EstimateCopyBound`, `EstimateSendSync`, `EstimateUnbounded`) instead of the generic `Estimate (T substituted)`, giving users precise visibility into how the linter resolved each generic parameter.

### Fixed
- Removed the `unsupported_const` early-return guard that caused all const-generic structs to be silently skipped during analysis.
- Fixed duplicate `has_generics` variable declaration.
- Resolved `ty::Const::from_usize` API mismatch — migrated to `ty::Const::from_target_usize()` for nightly-2026-04-16 compatibility.
- **[Reviewer Fix] Enum LF200 Coverage Gap:** `LF200` usage-scoring was only running on `ItemKind::Struct`, silently skipping all enum variants. Enum variants with co-located concurrent primitives (e.g., `Busy { counter: AtomicUsize, cell: UnsafeCell<u64> }`) now receive full MIR-based usage analysis, confidence scoring, and LF200/LF201 warnings — identical to struct handling.

### Known Limitation (Documented)
- **Usage score does not distinguish read vs write frequency.** The confidence formula treats all MIR field accesses equally. Write-once/read-many patterns (`OnceLock`/`OnceCell` lazy-init) may receive inflated VERY_HIGH severity scores. Planned fix in v0.4.1 with read/write weighted scoring.


## [0.3.0] - 2026-06-25
### Added
- **MIR-Based Field Usage Analysis Engine**: Introduced a production-grade MIR analysis pipeline that walks `optimized_mir()` bodies of all inherent impl methods to compute per-field usage scores. This replaces the v0.2.x structural-only approach with a combined structural + usage confidence model.
  - `[LF200]` (Warn): Usage-aware false sharing detection. Fires when structural layout risk is confirmed by MIR usage evidence (field accesses in loops, atomic operations, `#[inline(always)]` hot paths). Includes intra-crate-only disclaimer.
  - `[LF201]` (Allow): Low-confidence structural hint. Emitted when structural analysis detects risk but no usage signal exists.
- **Type-Aware Field Access Extraction**: MIR `Place` projection chains are now walked with full type verification via `body.local_decls`, preventing false matches on unrelated structs' fields.
- **Atomic Operation Detection via Reference Tracing**: MIR creates temporary references (`_3 = &(*_1).0`) for atomic method receivers. A two-pass analysis now traces these `Ref`/`RawPtr` rvalues back to the originating field index, correctly attributing `fetch_add`, `store`, `load`, `swap`, and `compare_exchange` calls.
- **Loop Detection via CFG Dominator Back-Edges**: Identifies loop bodies using MIR control-flow graph dominator trees. Loop depth is weighted exponentially (`LOOP_BASE_WEIGHT=10^depth`, capped at depth 4).
- **Iterator Chain Detection**: Recognizes `Iterator::next`, `IntoIterator::into_iter`, `for_each`, `fold`, `map`, `filter`, and `collect` calls in MIR as virtual loop bodies (minimum loop_depth=1).
- **`#[inline(always)]` Hot Path Detection**: Detects methods annotated with `#[inline(always)]` via HIR attribute inspection and applies a 2x multiplier to their usage scores as a developer-provided hot-path signal.
- **Confidence Formula**: Implements `raw = structural_score + log₁₀(max(usage_score, 1) + 1) × 25` with four threshold levels: LOW (<25), MEDIUM (25-50), HIGH (50-75), VERY_HIGH (>75).
- **SharingEvidence Enum**: Tracks thread-sharing likelihood with three levels (None/Possible/Confirmed) and applies confidence bonuses (+0/+20/+50). Currently uses `is_freeze` heuristic for Possible detection.
- **`min_confidence` Configuration via `linefault.toml`**: Users can now suppress low-confidence warnings by creating a `linefault.toml` in their workspace root with `min_confidence = "MEDIUM"` (or `HIGH`, `VERY_HIGH`). The config is auto-discovered by walking parent directories.
- **Low Confidence Suppression**: When `usage_score == 0` AND `SharingEvidence == None`, LF200 warnings are automatically suppressed to eliminate noise on structs with no concurrent usage evidence.
- **UI Test Suite for LF200**: Added `tests/ui/lf200_usage_scoring.rs` with 3 test cases covering high-usage (loops + atomics), no-impl (structural-only), and single-method patterns. All `.stderr` files regenerated for v0.3.0 output format.

### Discovered & Documented
- **CRITICAL: `hir_body_owners()` + `optimized_mir()` Causes Incremental Compilation ICE**: Scanning all function bodies in a crate from within a `LateLintPass` triggers `lints_that_dont_need_to_run` query hash mismatch (`verify_ich.rs:80` panic). This means `SharingEvidence::Confirmed` detection (Arc<T> + spawn pattern matching) requires a separate pre-pass or callback-based architecture. Deferred to v0.4.0.
- **`tcx.optimized_mir()` from `LateLintPass` is Safe for Individual Methods**: Accessing MIR for specific `DefId`s (via `inherent_impls()` → `associated_items()` → `optimized_mir()`) does NOT cause query cycles or incremental compilation issues. This validates the core v0.3.0 architecture.

### Changed
- Merged `extract_field_access` and `extract_field_access_deep` into a single robust `extract_struct_field_access` function that uses `body.local_decls` for type verification through the full projection chain.
- `is_atomic_method_call` now uses `::store`, `::load`, `::swap` prefixes to avoid false matches on unrelated methods.
- `visit_rvalue_places` renamed to `visit_rvalue_places_typed` with body-aware type checking.

### Validated
- **UI Test Suite**: `cargo test ui` → 1 passed, 0 failed. All `.stderr` files match expected output.
- **Spike Test Suite**: 5 test structs all emit correct LF200 [VERY_HIGH] warnings:
  - BasicCounter: 4 accesses, 2 methods, raw=138.6
  - LoopyCounter: 4 accesses, 1 method, 2 in loops, raw=164.6
  - MatrixWorker: 4 accesses, 1 method, 2 in loops, raw=164.6
  - PureDataStruct: 0 accesses, 0 methods, raw=127.5 (structural-only)
  - SharedState: 6 accesses, 3 methods, raw=145.0
- **Baseline Verification (Phase 1 Complete)**:
  - Hashbrown: **0 LF200 warnings** ✅ (zero false positive rate maintained)
  - RipDedup: **3 LF200 warnings** ✅ (AppState [HIGH], LatencyHistogram [VERY_HIGH], Metrics [HIGH])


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
