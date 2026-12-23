<div align="center">
  <h1>🦀 LineFault</h1>
  <p><strong>A zero-overhead static analysis tool to detect cache-line false sharing risks in Rust concurrent structs.</strong></p>

  [![License](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](https://opensource.org/licenses)
  [![Rust: Nightly](https://img.shields.io/badge/Rust-Nightly-orange.svg)](https://rust-lang.github.io/rustup/concepts/channels.html#nightly-channel)
  [![Build Status](https://github.com/ddsha441981/linefault/actions/workflows/ci.yml/badge.svg)](https://github.com/ddsha441981/linefault/actions)
  [![GitHub Release](https://img.shields.io/github/v/release/ddsha441981/linefault.svg)](https://github.com/ddsha441981/linefault/releases)
</div>

<br/>

> **Built with [`cargo-dylint`](https://github.com/trailofbits/dylint), LineFault reads `rustc`'s computed type layout (byte offsets, alignment) and the HIR around atomic operations to flag likely cache-line false-sharing and over-strong memory orderings at compile time.**
>
> LineFault reports **heuristics for human review**, not proven defects. Its false-sharing lints are structural + usage-based; its memory-ordering lints are syntactic (HIR-level), not a formal happens-before proof. Treat every finding as "worth checking," not "definitely wrong."

## 📌 Table of Contents
- [What is False Sharing?](#-what-is-false-sharing)
- [Key Features](#-key-features)
- [Advanced Linting](#-advanced-linting-linefault_guarded_data)
- [Installation & Usage](#-installation--usage)
- [Known Limitations](#-known-limitations-v010)
- [Examples](#-examples)

---

## 🏎️ What is False Sharing?

If two fields that can be mutated independently (e.g., two `AtomicUsize` fields, or an `Atomic` and a `Mutex`) sit in the same CPU cache line, mutating one will automatically invalidate the cache line for the other across CPU cores. This causes massive cache coherency traffic, completely destroying parallel performance (often referred to as "cache thrashing").

LineFault solves this by computing the **actual byte offsets** of your struct fields post-compilation. It ignores declaration order and fully accounts for Rust's default `repr(Rust)` field repacking.

---

## 💡 Why LineFault?

Rust's borrow checker guarantees thread **safety** (no data races), but says nothing about thread **performance** or whether an ordering is stronger than it needs to be. LineFault targets that gap:

1. **Surfaces a silent cost:** False sharing doesn't crash your program or fail unit tests — two independently-mutated fields sharing a cache line just add coherency traffic. LineFault points at the clusters so you can decide whether to pad them.
2. **Points out over-strong orderings:** `SeqCst` is always correct but emits a full barrier (`lock; mfence` on x86, ~30–88 cycles depending on target). Where the surrounding code *looks like* a weaker ordering would suffice, LineFault says so — as a review hint, with an honest confidence label.
3. **Runs on real code without crashing:** LineFault has been run across `tokio`, `crossbeam`, `warp`, `rayon`, `dashmap`, `parking_lot`, `hashbrown`, and others on nightly-2026-04-16 with **zero compiler ICEs** and no out-of-memory failures (see [Validation](#-real-world-validation) for the measured numbers). The flags it emits are structural/syntactic heuristics, not verified bugs.

> **What LineFault does not do:** it does not benchmark your program, prove a speedup, or guarantee an ordering is safe to weaken. Any performance number depends entirely on your workload, contention, and hardware — measure before and after any change it suggests.

---

## ✨ Key Features

- **Architecture-Aware Detection:** Cache line boundaries are hardware-dependent. LineFault uses rules derived from `crossbeam`:
  - `128 bytes`: x86_64 (accounts for spatial prefetchers fetching adjacent 64-byte lines), aarch64, powerpc64.
  - `32 bytes`: arm, mips, mips64, sparc, hexagon.
  - `16 bytes`: m68k.
  - `256 bytes`: s390x.
  - `64 bytes`: everything else.
  > **Note:** `crossbeam::utils::CachePadded` pads to 64 bytes, which is insufficient by LineFault's 128-byte x86_64 standard. Therefore, two adjacent `CachePadded` fields may still be flagged by this lint as a potential false-sharing cluster.
- **Semantic Concurrency Detection:** Doesn't rely on string matching (`"Atomic"`, `"Mutex"`). It queries the `rustc` typing environment (`!ty.is_freeze`) to automatically detect *any* interior-mutable primitive containing an `UnsafeCell` (including `parking_lot`, `spin`, etc.).
- **Deep Recursive Traversal:** Flattens deeply nested structs and wrapper types to find exactly where the internal concurrency primitives sit in memory.
- **Array Sharding Detection:** Includes a dedicated `linefault_array_sharding` lint that catches anti-patterns like `[AtomicUsize; 8]` where adjacent elements share cache lines.
- **Soundness Guard (`linefault_packed_atomic`):** A strict `Deny`-by-default lint that catches concurrency primitives (like `AtomicUsize`) placed inside `#[repr(packed)]` structs, preventing critical misaligned atomic operations. *(Promoted to Deny-by-default in v0.4.3)*
- **Dual-Dimension Confidence Tagging:** Clearly labels each warning with two distinct tags:
  - `[Type Confidence]`: Indicates if types were exactly matched (`High`) or generic parameters had to be mocked (`Estimate (T substituted)`).
  - `[Alignment]`: Checks if your struct itself has the required `#[repr(align(128))]`. If not, it warns that the internal padding guarantees are `Unconfirmed`. (Note: Alignment is treated purely as diagnostic metadata and does not artificially inflate structural risk scores as of v0.4.3).
- **Safe Generic Substitution:** Gracefully handles generic structs using trait-bound-aware resolution via `tcx.predicates_of()`. `T: Copy` types are substituted with 8-byte dummies, `T: Send/Sync` with 128-byte cache-line dummies, and unbounded types with pessimistic 128-byte dummies. Const generics (`N`) are fully evaluated, injecting valid defaults or safe `N=1` fallbacks to compute accurate cache-line boundaries without monomorphization panics. *(Const Generics support added in v0.4.3)*

---

## 🧠 Memory Ordering Analysis (recalibrated in v0.5.0)

Beyond structural false-sharing, LineFault flags **over-strong memory orderings**. `Ordering::SeqCst` is always correct, but it emits a heavy barrier (`lock; mfence` on x86, `dmb ish` on ARM — roughly 30–88 cycles by target) where a weaker ordering would often do. LineFault points these out.

> **Honest scope (read this first):** This analysis is **syntactic (HIR-level)**, not a formal proof. It looks at the method called, the ordering argument, and nearby code (lock guards, `spawn`/`join`, channel sends) to *guess* when a weaker ordering is likely safe. It does **not** compute a happens-before relation over MIR. Every suggestion is a **review hint**, and the confidence label tells you how much evidence backs it. When in doubt, LineFault keeps the stronger ordering and says so.

**Warning codes:**
- **LF100 (Over-specified atomics):** Flags `SeqCst` on `load`, `store`, `swap`, `compare_exchange`, and `compare_exchange_weak` where a weaker ordering (`Acquire`/`Release`/`AcqRel`) is commonly sufficient. *(CAS support added in v0.5.0.)*
- **LF101 (Discarded counters):** Detects `fetch_add`/`fetch_sub` whose return value is discarded — a strong signal that no thread depends on the sequence — and suggests `Relaxed`.
- **LF102 (Heavy fences):** Flags explicit `std::sync::atomic::fence(SeqCst)` usages for review (no automatic downgrade — the correct replacement is context-dependent).

**Safety guard (v0.5.0):** LineFault detects store-load / SeqCst-fence protocols (seqlock, Dekker, IRIW) in the enclosing function. When one is present, it **caps confidence and prints "SeqCst may be REQUIRED here — do NOT downgrade without review,"** because these patterns genuinely rely on the full barrier. It prefers a missed optimization over an unsound suggestion.
- **Architecture-Aware & Configurable:** Cycle estimates dynamically adjust based on your compilation target (`aarch64` vs `x86_64`) and can be manually overridden via a `~/.linefault/latency.toml` configuration file.
  
  ```toml
  # ~/.linefault/latency.toml
  # Override default cycle cost estimates for your specific hardware
  
  [x86_64]
  seq_cst_barrier_cycles = 88
  relaxed_cycles = 0
  
  [aarch64]
  seq_cst_barrier_cycles = 30
  relaxed_cycles = 0
  ```
- **Honest confidence labels (v0.5.0):** Every suggestion carries one of three labels reflecting how much evidence supports it:
  - `PROVEN` — reserved for a future MIR happens-before proof; **not emitted today** (kept so the vocabulary doesn't lie about what exists).
  - `LIKELY` — a concrete syntactic signal is present: a discarded counter, a live lock guard covering the access, or a store-before-spawn / load-after-join edge.
  - `HEURISTIC` — plausible but unproven (plain loads/stores, CAS success orderings, fences). Review before changing.

  Prior versions stamped these as `HIGH`/`MEDIUM`, which overstated the evidence. v0.5.0 removed every hardcoded `HIGH`.
- **Context signals:** LineFault inspects the HIR around each atomic — lock guards (`Mutex`, `RwLock`), thread `spawn`/`join`, and channel sends — to decide between `LIKELY` and `HEURISTIC`. It never claims more certainty than the surrounding syntax provides.
- **Estimated gain:** The percentage figure in each note is the barrier-cycle reduction *for that single operation* under the configured latency table — not a whole-program speedup.

**Example (discarded counter — one of the stronger signals):**
```rust
// ❌ LineFault [LF101]: `fetch_add` uses SeqCst (lock; mfence, ~88 cycles) — stronger than required.
NEXT_ID.fetch_add(1, Ordering::SeqCst);
// = help: Result is discarded. This counter does not appear to be read for synchronization. `Ordering::Relaxed` is likely sufficient (mov on x86_64, ~0 cycles).
// = note: estimated gain: ~100% reduction in barrier overhead on this operation
// = note: confidence: LIKELY — the return value is discarded, so no thread reads and reacts to this value

// Candidate fix (verify it fits your synchronization):
NEXT_ID.fetch_add(1, Ordering::Relaxed);
```

> 🌍 **On real crates:** see the full [validation table](#-real-world-validation) (nightly-2026-04-16). In short — LineFault stays silent on lock-based or single-threaded crates (`dashmap`, `hashbrown` → 0 warnings) and fires on hand-rolled lock-free code (`tokio`, `crossbeam`), with the confidence label matched to the available evidence.

---

## 🔬 MIR Usage Analysis (v0.3.0)

LineFault v0.3.0 introduces **MIR-based field usage scoring** — moving beyond pure structural heuristics to analyze *how* your fields are actually accessed in code. This dramatically reduces false positives and provides production-grade confidence levels.

**New Warning Codes:**
- **LF200 (Usage-Aware False Sharing):** Fires when structural layout risk is confirmed by MIR usage evidence — field accesses in loops, atomic operations, and `#[inline(always)]` hot paths.
- **LF201 (Low-Confidence Hint):** Structural risk detected but no usage signal. `Allow` by default.

**How It Works:**
1. **MIR Body Analysis:** Walks `optimized_mir()` of every inherent impl method to track per-field reads, writes, and atomic operations.
2. **Loop Detection:** Uses CFG dominator-tree back-edge analysis to identify fields accessed inside loops (weighted 10x per nesting depth).
3. **Iterator Chain Detection:** Recognizes `.iter().map().filter()` patterns in MIR as virtual loops, scoring them identically to explicit `for` loops.
4. **Confidence Formula:** `raw = (structural_score + log₁₀(max(usage_score, 1) + 1) × 25) * [0.5 if InitOnceSync else 1.0]`, normalized to `LOW/MEDIUM/HIGH/VERY_HIGH` via inclusive lower-bound thresholds: `[0,25) LOW`, `[25,50) MEDIUM`, `[50,75) HIGH`, `[75,∞) VERY_HIGH` *(boundaries made inclusive in v0.4.6)*.
5. **Sharing Evidence:** Checks if the type has concurrent primitives (`!is_freeze`) to determine thread-sharing likelihood.

**Example Output:**
```
warning: [LF200] [VERY_HIGH] [Alignment: Unconfirmed] fields in `SharedState`
         are co-located AND accessed 6 times across 3 impl methods (0 in loops)
  = note: confidence raw=145.0, structural=120, usage=9, sharing=Possible
  = note: Note: usage score reflects intra-crate impl methods only.
          Downstream usage patterns are not visible to this analysis.
```

**Key Limitation:** Usage scoring only covers intra-crate `impl` methods. If your struct is primarily accessed by downstream crates, the usage score will be 0. The structural analysis still applies in this case.

> **LF200 is usage-gated (v0.6.2):** LF200 is *usage-aware* — it fires only when the co-located fields have an **observed intra-crate usage signal** (`usage_score > 0`). A risky struct with **zero** observed access (e.g. a type whose fields are only touched by downstream crates, invisible to intra-crate MIR analysis) is now reported as the low-confidence **`LF201 [Structural-only]`** hint, not `LF200 [VERY_HIGH]`. Previously the confidence math let a zero-usage struct escalate to `VERY_HIGH` on structural risk alone (a v0.4.1 "uncapped severity" artifact), which contradicted the usage-aware framing. `LF201` is `Warn`, so the structural risk is still surfaced — just honestly labeled, with a note reminding you that downstream usage is not visible here. Const-generic estimates (`LF204`) stay exempt (their layout is structural by nature).

> **Locks are not lock-free primitives (v0.6.1):** LF200 targets **lock-free** false sharing — atomics hammered across threads that share a cache line. `Mutex`, `RwLock`, and `Condvar` are `Sync`, so they used to slip past the `!Sync` primitive filter and get counted, producing false positives on lock-based structs (e.g. a single atomic beside a `Mutex` + `Condvar`, as in `crossbeam`'s `parker::Inner` / `wait_group::Inner`). LF200 now excludes these blocking locks (`std`, `parking_lot`, `spin`) from the co-located primitive count; a struct whose only lock-free atomic is a single field no longer fires. A genuine multi-atomic cluster that *also* holds a lock still fires (the lock is ignored, not the whole struct). The lock-word-vs-payload concern remains available via the opt-in [`linefault_guarded_data`](#-advanced-linting-linefault_guarded_data) lint.

### ⚙️ Configuring LF200 via `linefault.toml`

Create a `linefault.toml` in your workspace root to control LF200 behavior:

```toml
# linefault.toml

# Suppress warnings below this confidence level.
# Valid values: LOW, MEDIUM, HIGH, VERY_HIGH
min_confidence = "MEDIUM"

# Prevents stack overflow on deeply nested generic types.
# Truncates layout analysis if a struct exceeds this depth.
max_nesting_depth = 10
```

| Value | Effect |
|---|---|
| `LOW` (default) | Show all warnings |
| `MEDIUM` | Suppress LOW confidence warnings |
| `HIGH` | Only show HIGH and VERY_HIGH |
| `VERY_HIGH` | Only show VERY_HIGH (strictest) |

**Automatic suppression:** Even without a config file, a low-confidence structural hint is suppressed when `usage_score == 0` (a risky struct with no proven intra-crate access is pure structural noise). *(Corrected in v0.5.1: the guard previously also required `SharingEvidence == None`, but a risky struct is always non-`Freeze` so its evidence is always at least `Possible` — the `None` condition never held and zero-usage hints leaked through. Confirmed cross-thread evidence is handled separately via LF202/LF203.)*

> **Scoring consistency (v0.5.2):**
> - **Structural score is now identical for enums and structs.** The enum-variant path previously carried a stale `align >= cache_line ⇒ 100` shortcut that the struct path had already dropped in v0.4.3's alignment-decoupling. An aligned enum (`#[repr(align(N))]`) whose concurrent atomics are actually *far apart* was over-scored a maximal `100`; both paths now score purely by field **span**, so alignment no longer inflates structural risk regardless of container kind.
> - **Read-score truncation is intentional and documented.** A read-only field accessed `< 10` times *outside any loop* scores `0` (`reads × 0.1 < 1.0`, floored by integer cast) — cold read-only access is low-signal on x86 TSO, and the loop factor rescues hot read-only fields. This is by design, not a missed access.

---

## 🕵️ Cross-Thread Data Flow Tracking (v0.4.0)

LineFault v0.4.0 completes the engine with **cross-thread data flow analysis**, acting as a definitive multiplier for false sharing risk. While structural and usage analysis (v0.3.0) prove a struct is vulnerable and heavily used, v0.4.0 definitively proves that the struct is actually being shared across multiple thread cores.

**New Warning Codes:**
- **LF202 (Arc + Spawn - CRITICAL):** Fired when a struct with structural risk is definitively cloned via `Arc::clone<T>` and subsequently captured inside a thread boundary (`std::thread::spawn`, `tokio::spawn`, or `rayon::spawn`).
- **LF203 (Scoped Spawn - HIGH):** Fired when a struct is captured by reference (`&T`) inside a scoped thread (`std::thread::scope`, `crossbeam::scope`), proving concurrent access without the need for an `Arc`. *(v0.5.4: also fires when the closure captures individual **fields** (`shared.reads`) rather than the whole struct — see the disjoint-capture note below.)*

**How It Works:**
LineFault hooks into `LateLintPass::check_body` to safely perform MIR traversal across all function bodies in your crate:
1. It scans for calls to `Arc::clone` and extracts the target generic `T`.
2. It scans for closures passed into thread-spawning APIs (`spawn`) or cross-thread channel sends (`tx.send`).
3. It analyzes the closure's `upvar_tys()` or the channel message type to trace if the `Arc<T>` or a raw reference `&T` was moved across the thread boundary.
4. If a struct matches both structural false-sharing conditions and cross-thread movement, the engine fires LF202/LF203 regardless of the usage thresholds that gate LF200.

> **Confidence honesty (v0.5.1):** LF202/LF203 previously stamped a hardcoded `[Confidence: HIGH]`. They now emit the engine's **computed** `ConfidenceLevel` (`LOW`/`MEDIUM`/`HIGH`/`VERY_HIGH`) plus a `confidence raw=…, structural=…, usage=…` note — the same vocabulary as LF200/LF204. The `[Thread-Sharing: Confirmed (…)]` tag still marks the genuinely proven cross-thread edge; only the invented confidence number was corrected.

> **Evidence detection revived (v0.5.3):** two of these confirmed-sharing branches were silently **dead** on recent toolchains and fell through to the weaker structural LF200:
> - **LF202 Arc+spawn** — `Arc::clone(&x)` / `x.clone()` lower to the *trait* method `std::clone::Clone::clone` (Self = `Arc<T>`), which the old detector missed. Detection now recognizes the trait-lowered form, so the common Arc-sharing idiom fires LF202 again.
> - **LF203 scoped** — the detector anchored on the inner `Scope::spawn`, which is inlined out of `optimized_mir` in optimized builds. It now anchors on the **outer `std::thread::scope`** call (present at every opt level; the captured struct rides the outer closure's upvars via capture propagation).
>
> Both were false-negatives, not false-positives. See `brain/versions/v0.5.3.md` for the MIR spike and the F9 outer-scope heuristic caveat.

> **Disjoint field captures (v0.5.4):** the v0.5.3 LF203 revive only covered scoped closures that capture the **whole struct** (e.g. a method call `stats.tick()` on `&stats`). When the closure instead touches **individual fields** (`shared.reads.fetch_add(..)`), Rust edition ≥ 2021 **RFC 2229 disjoint closure captures** make the outer `thread::scope` closure capture `&shared.reads` / `&shared.writes` *separately* — the owning struct never appears in `upvar_tys()`, so LF203 fell back to LF200. The scoped extraction now also walks the closure's capture **places** (`tcx.closure_captures`) and resolves each place's `base_ty` (the root captured local) back to the owning struct, so a field capture still traces to it. Whole-struct captures are unaffected, and an external re-run (crossbeam) shows no false-positive change. See `plan/spike_lf203_disjoint_capture.md`.

---

## 🛠️ Configuration & Advanced Linting

To explicitly configure LineFault in your source code (e.g., to deny false sharing or enable the advanced `guarded_data` lint), you must register the tool. Add the following to your crate root (`lib.rs` or `main.rs`):

```rust
#![feature(register_tool)]
#![register_tool(linefault)]

// Configure the basic structural lint
#![warn(linefault)] // or #![deny(linefault)]

// Enable the opt-in advanced lint for lock-guarded payloads (e.g. Issue #117470)
#![warn(linefault::linefault_guarded_data)]
```

### Why `linefault_guarded_data` is opt-in:
In the standard library's `RwLock` (Issue #117470), false sharing occurred between the primitive lock state (`sys::RwLock`) and the generic payload `data`. Because the payload is not a concurrent primitive itself, the default `linefault` lint ignores this pattern to prevent extremely high false-positive rates on safe, idiomatic lock-guarded structs. The `linefault_guarded_data` lint specifically targets this destructive pattern.

---

## 🚀 Installation & Usage

You must have `cargo-dylint` installed. LineFault relies on compiler internals, so it runs on a specific nightly toolchain.

```bash
cargo install cargo-dylint@6.0.1 dylint-link@6.0.1
```

Run LineFault on your repository:
```bash
# Clone the linter
git clone https://github.com/ddsha441981/linefault.git
cd linefault && cargo build

# Go to your own rust project
cd ../your-rust-project

# Run the linter dynamically
DYLINT_LIBRARY_PATH=../linefault/target/debug cargo dylint --lib linefault
```

### ⚠️ Applying fixes with `cargo fix` — read before you run

LineFault's memory-ordering warnings (LF100/101/102) carry a `span_suggestion`. Because the
`LIKELY`-confidence ones are tagged `MachineApplicable`, **`cargo fix` will apply them
automatically** — it will rewrite `Ordering::SeqCst` to a weaker ordering (`Relaxed`/`Acquire`/
`Release`/`AcqRel`) in your source. This is **not** a verified-safe transformation:

- `LIKELY` means "strong *syntactic* evidence," not a proven happens-before relation. **Always
  review the diff** `cargo fix` produces and confirm the weaker ordering fits your actual
  synchronization before committing it.
- `HEURISTIC` suggestions are tagged `MaybeIncorrect` and are **not** auto-applied (they show up
  in IDEs / `--broken-code` only).
- Where LineFault detects a store-load / SeqCst-fence protocol (seqlock, Dekker, IRIW), it caps
  the suggestion to `HEURISTIC` on purpose, so those are never auto-downgraded.

> Rule of thumb: treat a `cargo fix` ordering change like a hand-written one — it alters
> concurrency semantics. Review it, don't rubber-stamp it.

**False-sharing padding fixes (LF200–204, since v0.6.0)** carry a
`crossbeam_utils::CachePadded<T>` suggestion tagged `MaybeIncorrect`, so `cargo fix` **never**
applies them automatically. Wrapping a field's type also requires updating every construction site
(`T::new(..)` → `CachePadded::new(T::new(..))`) and adding `crossbeam-utils` — a multi-site edit that
must be reviewed, not auto-applied. The suggestion and its notes are shown in the diagnostic to guide
that reviewed change. (`#[repr(align(N))]` is intentionally *not* suggested for fields within one
struct — it moves the struct start, not the siblings, so it does not resolve intra-struct false
sharing.)

---

## ⚠️ Known Limitations (v0.5.4)

LineFault is a **structural + usage + syntactic heuristic**, not a strict semantic guarantee. Please be aware of the following scope limitations:

0. **Memory ordering is syntactic, not proven:** The LF100/101/102 suggestions come from HIR pattern-matching (method name, ordering argument, nearby guards/spawns/sends), *not* a MIR happens-before proof. A `LIKELY` label means "strong syntactic evidence," not "verified safe." Never apply an ordering downgrade without understanding the synchronization yourself — especially around store-load protocols, where LineFault deliberately caps confidence and warns against downgrading. The `PROVEN` confidence tier exists in the code but is intentionally never emitted until a real MIR proof backs it.
1. **Downstream Usage Blindness:** LF200's usage scoring analyzes inherent `impl` methods, trait methods, and methods on structural wrappers. However, purely downstream access patterns outside the crate being compiled remain invisible.
2. **Generics Substitution Strategy:** Generic type parameters are resolved using trait-bound-aware sizing (`Copy` → 8B, `Send/Sync` → 128B, unbounded → 128B). Const generics use declared defaults or fallback to `N=1`. While this prevents monomorphization panics and provides safe estimates, the computed offsets remain approximations — actual monomorphized layouts may differ.
3. **`repr(Rust)` Unstable Field Ordering:** For struct fields with identical alignments, the compiler determines layout order using undocumented heuristics (like size-aware grouping, e.g., `rust-lang/rust#102750`). LineFault calculates offsets based on these current rules, but the compiler explicitly reserves the right to change this logic without notice. Therefore, observed field reordering should not be treated as a stable guarantee across nightly versions. You can verify your exact build's layout using `RUSTFLAGS="-Z print-type-sizes" cargo +nightly build`.
4. **Max Nesting Depth Limit:** To prevent stack overflows and excessive compilation overhead, LineFault's recursive layout analysis truncates at a configurable nesting depth (default 10, configurable via `max_nesting_depth` in `linefault.toml`). When truncation occurs, a transparent diagnostic note is emitted.
5. **Raw Pointer / `unsafe` Internals (AtomicCell):** Types that manipulate fields through raw pointer operations (`ptr::write`, `ptr::read`, `transmute`) instead of direct field projections will show artificially low usage scores. For example, `crossbeam::AtomicCell<T>` shows 1 field access across 110 methods because its internal operations are opaque to MIR `Place::Field` tracking. This is a fundamental MIR limitation, not a bug.
6. **Consuming Iterators (`IntoIter`):** May appear with structural confidence scores because they inherit the parent struct's concurrent field layout. However, `IntoIter` types take ownership via `into_iter()` and cannot be shared across threads — treat structural warnings on consuming iterators as informational only.
7. **Thread-Local False Positives:** While v0.4.3 suppresses structs inside `thread_local!` and Rayon's worker-state, custom thread-local schedulers may still receive LF200 warnings if they don't use standard thread-local APIs.

### 🧪 Feature Support Matrix

| Feature          | Status |
| ---------------- | ------ |
| Structs          | ✅      |
| Nested structs   | ✅      |
| Generic wrappers | ✅      |
| Tuples           | ✅      |
| Type aliases     | ✅      |
| Macros           | ✅      |
| Arrays           | ✅      |
| repr(C)          | ✅      |
| repr(align)      | ✅      |
| Const generics   | ✅      |
| MIR Usage Scoring (LF200) | ✅ |
| Iterator Chain Detection  | ✅ |
| Loop Depth Weighting      | ✅ |
| SharingEvidence (Confirmed) | ✅ |
| Channel Sharing (LF202)   | ✅ |
| Thread-Local Suppression  | ✅ |
| Enums            | ✅      |
| Unions           | ❌     |

**Status Notes & Future Work:**
* ✅ **Const Generics (v0.4.3):** Fully supported. Const generic parameters are resolved via `tcx.const_param_default()` with a safe `N=1` fallback. Structs like `Bucket<N>` and `[AtomicUsize; N]` are now analyzed without monomorphization panics.
* ✅ **Enums:** Fully supported. LineFault analyzes each enum variant independently, accurately calculating byte offsets by accounting for the enum's tag (discriminant) size and memory layout. *(v0.5.2: enum structural scoring now uses the same span-ladder as structs — an aligned enum with a wide field span is no longer over-scored.)*
* ❌ **Unions:** Permanently unsupported. All fields in a union overlap at the exact same byte offset (`0`). Modifying multiple fields concurrently in a union is inherently a Data Race/Undefined Behavior, making cache-line false sharing irrelevant.

### 🤔 Why not Clippy?

Clippy reasons about Rust syntax and idioms.  
LineFault reasons about compiler-computed memory layouts.  
They solve different problems.

<a name="-real-world-validation"></a>
### 🛡️ Real-World Validation

*Last run: LineFault v0.6.4 (branch `fix/v0.6.4-enum-usage-isolation`, commit `ab40ba3`), 2026-08-25, Rust nightly-2026-04-16, x86_64 (128-byte cache line). Cold run — every panel crate `cargo clean`ed first. Counts are `warning: [LF…]` headers from the `scripts/run_verification.sh` harness; per-crate panel SHAs and full detail in [`scripts/verification_latest.md`](scripts/verification_latest.md).*

| Crate | Version | Warns | LF200 | LF201 | Ordering (LF10x) | ICE | Notes |
|---|---|---|---|---|---|---|---|
| **tokio** | 1.52.3 | 135 | 10 | 17 | 69 | 0 | Largest atomic surface; CAS (`compare_exchange`/`swap`) drives the ordering hits — 15 of them are the new v0.6.4 CAS *failure*-ordering checks |
| **crossbeam** | 0.8.4 | 128 | 3 | 7 | 106 | 0 | Lock-free core; v0.6.1 lock-filter + v0.6.2 usage-gate cut LF200 20→3, with 7 zero-usage structs demoted to LF201; 4 new failure-ordering hits in v0.6.4 |
| **rayon** | 1.12.0 | 26 | 3 | 2 | 11 | 0 | Worker-state suppression holds |
| **parking_lot** | 0.12.5 | 0 | 0 | 0 | 0 | 0 | Pure lock crate → correctly silent |
| **dashmap** | 7.0.0-rc2 | 0 | 0 | 0 | 0 | 0 | Lock-based sharding + `CachePadded` → correctly silent (no false positives) |
| **hashbrown** | 0.17.1 | 0 | 0 | 0 | 0 | 0 | Single-threaded core, no atomics → correctly silent |
| **pulse_map** | 0.6.0 | 2 | 1 | 0 | 0 | 0 | — |
| **torture_test** | local | 23 | 0 | 6 | 0 | 0 | `#[repr(packed)]` + atomic → `deny` exit 1, as intended |
| **torture_tests** | local | 21 | 0 | 8 | 0 | 0 | Packed-atomic torture suite → `deny` exit 1, by design |
| **TOTAL** | **9/9 pass** | **335** | **17** | **40** | **186** | **0** | 0 panics/ICE across all crates |

> **`warp` (workspace, git) was not re-run for v0.6.4** and is therefore absent from the table above.
> Its last measurement, at v0.6.3, was 53 warns / 6 LF200 / 12 LF201 / 15 LF10x, **0 ICE** — a full
> run takes ~10 minutes on its own. Those numbers predate the v0.6.4 CAS failure-ordering check, so
> its LF10x would likely be higher today. The `LF200 23 → 17` and `LF201 52 → 40` deltas versus the
> v0.6.3 table are **entirely warp's absence**, not a behaviour change: every crate re-run in v0.6.4
> reported identical LF200 and LF201 counts to v0.6.3.

**What this shows (and doesn't):**
- **Robustness:** zero `rustc` ICEs across all 9 re-run crates — 9/9 passed (and 10/10 including `warp` when it was last run, at v0.6.3).
- **No spraying:** crates that use locks or no atomics (`parking_lot`, `dashmap`, `hashbrown`) produce **0** ordering/false-sharing warnings — LineFault is silent when there's nothing to say.
- **Usage-aware honesty (v0.6.2):** 40 structurally-risky-but-zero-usage structs are surfaced as the low-confidence `LF201` hint rather than escalated to `LF200 [VERY_HIGH]` — e.g. 7 of crossbeam's former LF200 hits now correctly report as LF201.
- **CAS failure orderings are real (v0.6.4):** 19 of the 186 ordering hits are `SeqCst` *failure* orderings that no earlier release inspected — 15 in tokio, 4 in crossbeam.
- These are **counts of heuristic flags**, not confirmed bugs or measured speedups. Reproduce them yourself with `scripts/run_verification.sh` (see [Installation & Usage](#-installation--usage)).

---

## 📖 Examples

### Bad Code ❌
```rust
use std::sync::atomic::AtomicUsize;
struct State {
    read_count: AtomicUsize,
    write_count: AtomicUsize,
}
```
**Warning:** `warning: [Type Confidence: High] [Alignment: Unconfirmed] Heuristic: concurrent primitives \`read_count\`, \`write_count\` are clustered (span < 128 bytes, offsets 0, 8)...`

### Good Code ✅
```rust
use std::sync::atomic::AtomicUsize;

#[repr(align(128))]
struct AlignedAtomic(AtomicUsize);

struct State {
    read_count: AtomicUsize,
}
```

---

## About the Author

**Deendayal Kumawat**  

📬 **Email:** [deendayal_kumawat@hotmail.com](mailto:deendayal_kumawat@hotmail.com)  
🔗 **LinkedIn:** [deendayal-kumawat](https://www.linkedin.com/in/deendayal-kumawat/)  
🐙 **GitHub:** [ddsha441981](https://github.com/ddsha441981)  
🆇 **X (Twitter):** [@ddsha44198](https://x.com/ddsha44198)  
✍️ **Medium:** [@ddsha441981](https://medium.com/@ddsha441981)  

### Registries & Artifacts
- 🦀 **Crates.io:** [ddsha441981](https://crates.io/users/ddsha441981)
- ☕ **Maven Central:** [io.github.ddsha441981](https://mvnrepository.com/artifact/io.github.ddsha441981)
- 🐳 **Docker Hub:** [ripdedup](https://hub.docker.com/u/ripdedup)

### Recent Publications
- **Research Paper:** Kumawat, D. (2026). *Project Lethe: Edge Intelligence and Continual Learning System Architecture (4.2.0)*. Zenodo. [DOI: 10.5281/zenodo.20531995](https://doi.org/10.5281/zenodo.20531995)

---

## 📜 License

Licensed under either of:
- MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)

At your option.
