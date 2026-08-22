//! # MIR Usage Analysis — Step 0 Spike (v0.3.0)
//!
//! This module is a **proof-of-concept** to validate that MIR-based field usage
//! analysis is architecturally feasible inside a `LateLintPass`.
//!
//! ## What this spike verifies:
//! 1. `tcx.optimized_mir()` can be called from `check_item` without query cycles
//! 2. `tcx.inherent_impls()` correctly enumerates impl methods for a struct
//! 3. MIR `Place` projection chains can be walked to detect field accesses
//! 4. Loop detection via CFG back-edges using `dominators()` works
//!
//! ## What this does NOT do (yet):
//! - Iterator chain detection (v0.3.0 Phase 1)
//! - `#[inline(always)]` scoring (v0.3.0 Phase 1)
//! - SharingEvidence analysis (v0.3.0 Phase 2)
//! - Confidence formula integration (v0.3.0 Phase 1)

use rustc_lint::{LateContext, LateLintPass};
use rustc_middle::mir::{self, BasicBlock, TerminatorKind};
use rustc_middle::ty::{self, TyCtxt};
use rustc_session::{declare_lint, declare_lint_pass};
use rustc_span::def_id::DefId;
use std::collections::HashMap;

// ============================================================================
// Data Structures (from corrected plan Section 4, Phase 1)
// ============================================================================

/// Per-field usage statistics collected from MIR analysis.
/// Tracks how a struct field is accessed across all impl methods in the same crate.
#[derive(Debug, Default, Clone)]
pub struct FieldUsageStats {
    pub direct_reads: u32,
    pub direct_writes: u32,
    pub atomic_ops: u32,
    pub loop_body_hits: u32,
    pub nested_loop_hits: u32,
    /// Accesses inside #[inline(always)] methods (plan: hot path signal)
    pub in_inline_always: u32,
    pub method_count: u32,
}

pub type FieldKey = (Option<u32>, usize);

/// Result of MIR usage analysis for a single struct.
#[derive(Debug, Default)]
pub struct StructUsageReport {
    pub field_stats: HashMap<FieldKey, FieldUsageStats>,
    pub methods_analyzed: Vec<String>,
    pub errors: Vec<String>,
}

/// Confidence level for usage-aware false sharing warnings.
/// Thresholds from corrected plan Section 4:
///   raw < 25  : LOW
///   25-50     : MEDIUM
///   50-75     : HIGH
///   > 75      : VERY_HIGH
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ConfidenceLevel {
    Low,
    Medium,
    High,
    VeryHigh,
}

impl std::fmt::Display for ConfidenceLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Low => write!(f, "LOW"),
            Self::Medium => write!(f, "MEDIUM"),
            Self::High => write!(f, "HIGH"),
            Self::VeryHigh => write!(f, "VERY_HIGH"),
        }
    }
}

/// Concurrency classification for struct fields (v0.4.1).
/// Determines how a field's type affects false-sharing scoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConcurrencyClass {
    /// Standard concurrent type. Weight = 1.0 (no discount).
    Normal,
    /// Types like Cell, RefCell, Rc, std::cell::OnceCell that are !Sync.
    /// Weight = 0 (completely excluded from scoring).
    NeverShareable,
    /// Types like OnceLock, LazyLock that are write-once/read-many.
    /// Weight = 0.5 (discounted, as contention window is minimal).
    InitOnceSync,
    /// Blocking locks: Mutex, RwLock, Condvar (std + parking_lot + spin).
    /// Sync, so not caught by the !Sync `NeverShareable` filter, but LineFault's
    /// remit is *lock-free* false sharing — a lock word is not an atomic that
    /// gets hammered lock-free from multiple threads. Weight = 0 (excluded from
    /// the false-sharing primitive count). The lock-vs-data concern is still
    /// available via the opt-in `LINEFAULT_GUARDED_DATA` lint. (v0.6.1, Cause B)
    BlockingSync,
}

impl ConcurrencyClass {
    /// Returns the scoring discount multiplier for this class.
    pub fn discount(&self) -> f64 {
        match self {
            Self::NeverShareable => 0.0,
            Self::BlockingSync => 0.0, // v0.6.1: locks excluded from false-sharing scoring
            Self::InitOnceSync => 1.0, // Discount is applied globally in compute_confidence
            Self::Normal => 1.0,
        }
    }
}

/// Classify a field's type into a ConcurrencyClass using exact path matching.
///
/// Distinguishes `std::cell::OnceCell` (!Sync, NeverShareable) from
/// `std::sync::OnceLock` (Sync, InitOnceSync) — substring matching would
/// conflate these two very different types.
pub fn classify_field_type<'tcx>(tcx: TyCtxt<'tcx>, field_ty: ty::Ty<'tcx>) -> ConcurrencyClass {
    let mut visited = std::collections::HashSet::new();
    classify_field_type_inner(tcx, field_ty, &mut visited)
}

fn classify_field_type_inner<'tcx>(
    tcx: TyCtxt<'tcx>,
    field_ty: ty::Ty<'tcx>,
    visited: &mut std::collections::HashSet<rustc_span::def_id::DefId>,
) -> ConcurrencyClass {
    if let ty::Adt(adt_def, args) = field_ty.kind() {
        let def_id = adt_def.did();
        let path = tcx.def_path_str(def_id);
        
        // NeverShareable: !Sync types that should never be flagged
        if matches!(path.as_str(),
            "core::cell::Cell" | "std::cell::Cell"
            | "core::cell::RefCell" | "std::cell::RefCell"
            | "alloc::rc::Rc" | "std::rc::Rc"
            | "core::cell::OnceCell" | "std::cell::OnceCell"
        ) {
            return ConcurrencyClass::NeverShareable;
        }
        
        // InitOnceSync: Sync types with write-once/read-many semantics
        if matches!(path.as_str(),
            "std::sync::OnceLock" | "core::sync::OnceLock"
            | "std::sync::LazyLock" | "core::sync::LazyLock"
            | "once_cell::sync::OnceCell"
            | "once_cell::sync::Lazy"
        ) {
            return ConcurrencyClass::InitOnceSync;
        }

        // BlockingSync (v0.6.1, Cause B): blocking locks. Sync (so not NeverShareable),
        // but not a lock-free atomic — excluded from false-sharing primitive counting.
        // Curated path list: std + parking_lot + spin. lock-vs-data concern stays
        // reachable via the opt-in LINEFAULT_GUARDED_DATA lint.
        if matches!(path.as_str(),
            "std::sync::Mutex" | "std::sync::RwLock" | "std::sync::Condvar"
            | "parking_lot::Mutex" | "parking_lot::RwLock" | "parking_lot::Condvar"
            | "parking_lot::FairMutex" | "parking_lot::ReentrantMutex"
            | "spin::Mutex" | "spin::RwLock"
            | "spin::mutex::Mutex" | "spin::rwlock::RwLock"
        ) {
            return ConcurrencyClass::BlockingSync;
        }

        if !visited.insert(def_id) {
            return ConcurrencyClass::Normal;
        }

        // Recursively check fields of the struct/enum
        let mut has_init_once = false;
        let mut has_normal = false;
        let mut has_blocking = false;

        for field in adt_def.all_fields() {
            let inner_ty = field.ty(tcx, args);
            if !inner_ty.is_freeze(tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                let inner_class = classify_field_type_inner(tcx, inner_ty, visited);
                match inner_class {
                    ConcurrencyClass::NeverShareable => return ConcurrencyClass::NeverShareable,
                    ConcurrencyClass::InitOnceSync => has_init_once = true,
                    ConcurrencyClass::BlockingSync => has_blocking = true,
                    ConcurrencyClass::Normal => has_normal = true,
                }
            }
        }

        visited.remove(&def_id);

        // Priority: a real lock-free primitive (Normal) dominates — a wrapper holding
        // both an atomic and a lock can still false-share via the atomic. Only when a
        // wrapper is *purely* locks does it classify BlockingSync (and get excluded).
        if has_normal {
            return ConcurrencyClass::Normal;
        } else if has_init_once {
            return ConcurrencyClass::InitOnceSync;
        } else if has_blocking {
            return ConcurrencyClass::BlockingSync;
        }
    } else if let ty::Array(elem_ty, _) | ty::Slice(elem_ty) = field_ty.kind() {
        if !elem_ty.is_freeze(tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
            return classify_field_type_inner(tcx, *elem_ty, visited);
        }
    } else if let ty::Tuple(tys) = field_ty.kind() {
        let mut has_init_once = false;
        let mut has_normal = false;
        let mut has_blocking = false;
        for inner_ty in tys.iter() {
            if !inner_ty.is_freeze(tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                let inner_class = classify_field_type_inner(tcx, inner_ty, visited);
                match inner_class {
                    ConcurrencyClass::NeverShareable => return ConcurrencyClass::NeverShareable,
                    ConcurrencyClass::InitOnceSync => has_init_once = true,
                    ConcurrencyClass::BlockingSync => has_blocking = true,
                    ConcurrencyClass::Normal => has_normal = true,
                }
            }
        }
        if has_normal {
            return ConcurrencyClass::Normal;
        } else if has_init_once {
            return ConcurrencyClass::InitOnceSync;
        } else if has_blocking {
            return ConcurrencyClass::BlockingSync;
        }
    }
    
    ConcurrencyClass::Normal
}

/// Classification of atomic operations for read/write weighting (v0.4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtomicOpKind {
    /// Atomic load — classified as a read
    Read,
    /// Atomic store, fetch_add, compare_exchange, etc. — classified as a write
    Write,
}

/// Loop weight base from corrected plan (Section 4):
/// depth 1 = 10, depth 2 = 100, depth 3 = 1000, capped at depth 4 = 10000
const LOOP_BASE_WEIGHT: u32 = 10;

/// Detailed tracking for confirmed cross-thread sharing (v0.4.0 Phase 2 & 3).
#[derive(Debug, Default, Clone)]
pub struct ConfirmedEvidence {
    pub clone_site: Option<rustc_span::Span>,
    pub spawn_site: Option<rustc_span::Span>,
    pub scoped_ref_site: Option<rustc_span::Span>,
    pub channel_send_site: Option<rustc_span::Span>,
}

/// Sharing evidence level for a struct (corrected plan Section 4, line 370-414).
///
/// Tracks whether a struct is actually shared across threads:
///   None      → No Arc, no spawn, no channel involving this type
///   Possible  → Type implements Send + Sync (can cross threads)
///   Confirmed → Verified: Arc<T> cloned AND moved into spawn/channel
///
/// Confidence boost: Confirmed = +50, Possible = +20, None = +0
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SharingEvidence {
    None,
    Possible,
    Confirmed,
}

impl SharingEvidence {
    /// Confidence bonus for the combined formula
    pub fn confidence_bonus(&self) -> u32 {
        match self {
            Self::None => 0,
            Self::Possible => 20,
            // NOTE (F2, v0.5.1): currently unreachable. `detect_sharing_evidence` only ever
            // returns None/Possible; Confirmed cross-thread evidence is scored separately via
            // `confirmed_types` → LF202/203. This arm is retained for future wiring — do NOT
            // route Confirmed through both paths or the +50 will be double-counted.
            Self::Confirmed => 50,
        }
    }
}

/// Detect sharing evidence for a struct type.
///
/// This function ONLY distinguishes Freeze vs non-Freeze for the structural bonus:
///   - Freeze (no atomics/UnsafeCell)     → None
///   - non-Freeze (concurrency primitive) → Possible
///
/// It intentionally never returns `Confirmed`. Confirmed cross-thread evidence
/// (Arc::clone + spawn / channel send / scoped capture) is detected separately in
/// `check_body` via `confirmed_types` and drives LF202/203 directly — see the
/// `confidence_bonus` NOTE. Do not add Confirmed here or the +50 will double-count.
pub fn detect_sharing_evidence<'tcx>(
    cx: &LateContext<'tcx>,
    struct_def_id: DefId,
) -> SharingEvidence {
    let tcx = cx.tcx;
    let ty = tcx.type_of(struct_def_id).instantiate_identity();

    // Check 1: Is the type likely Send + Sync?
    // Heuristic: if it has non-Freeze fields (atomics, UnsafeCell), it's designed
    // for concurrent use and almost certainly Send + Sync.
    // Full trait query deferred to v0.3.1 (API differences across nightly versions).
    let typing_env = ty::TypingEnv::fully_monomorphized();
    if ty.is_freeze(tcx, typing_env) {
        // All fields are Freeze — no concurrent primitives, likely not shared
        return SharingEvidence::None;
    }
    // Has non-Freeze fields (atomics/UnsafeCell) → at minimum Possible.
    // These types are designed for concurrent access.
    //
    // Note: The actual Dataflow/Escape Analysis (Arc + spawn scan) and
    // the hir_body_owners() ICE fix were successfully implemented and 
    // shipped in v0.4.0 via LateLintPass::check_body.
    SharingEvidence::Possible
}

// ============================================================================
// Call Recognition Helpers (v0.4.0 Phase 2 & 3)
// ============================================================================
//
// ⚠️ HEURISTIC PATH MATCHING (v0.4.6 I6) ⚠️
// The detectors below (is_thread_spawn, is_scoped_spawn, is_channel_send,
// is_thread_local_with) match against `tcx.def_path_str(..)`, which rustc treats
// as "display-only, unstable". On a nightly/toolchain bump these strings can shift,
// and `::send`-style suffix checks can partially match unrelated items. RE-VERIFY
// these 5 detectors on every toolchain bump (see brain/06_config_and_testing.md).
// Prefer the assoc-item + impl-type pattern used in `is_arc_clone` when hardening
// any of these — it resolves through the def-id rather than the display string.

/// Helper: Checks if the given def_id is `std::sync::Arc::clone` or `alloc::sync::Arc::clone`.
///
/// `generic_args` is the call's substitution list (`ty::FnDef(_, generic_args)`); `generic_args[0]`
/// is the `Self` type of the clone. It is needed for the v0.5.3 (F8) trait-lowered form below.
pub fn is_arc_clone<'tcx>(tcx: TyCtxt<'tcx>, def_id: DefId, generic_args: ty::GenericArgsRef<'tcx>) -> bool {
    let path = tcx.def_path_str(def_id);
    if path == "alloc::sync::Arc::<T, A>::clone" || path == "alloc::sync::Arc::<T>::clone" || path == "std::sync::Arc::<T>::clone" {
        return true;
    }

    // Robust check via associated item (inherent `impl Arc { fn clone }`).
    if let Some(assoc) = tcx.opt_associated_item(def_id) {
        if assoc.name().as_str() == "clone" {
            if let Some(impl_did) = assoc.impl_container(tcx) {
                let impl_ty = tcx.type_of(impl_did).instantiate_identity();
                if let ty::Adt(adt_def, _) = impl_ty.kind() {
                    let struct_path = tcx.def_path_str(adt_def.did());
                    if struct_path == "alloc::sync::Arc" || struct_path == "std::sync::Arc" {
                        return true;
                    }
                }
            }

            // v0.5.3 (F8): trait-lowered clone. On this toolchain `Arc::clone(&x)` and `x.clone()`
            // lower in `optimized_mir` to the TRAIT method `std::clone::Clone::clone`, with the
            // `Self` type (`= Arc<T>`) in `generic_args[0]`. For a trait-method def-id
            // `impl_container()` is `None`, so the branch above bails — decide Arc-ness directly
            // from the `Self` type instead. Extraction is unchanged: the call-site peels the `Arc`
            // layer via `peel_transparent_wrappers`, so both the inherent (`args[0] = T`) and trait
            // (`args[0] = Arc<T>`) forms converge to the same inner `T`.
            if let Some(self_ty) = generic_args.get(0).and_then(|a| a.as_type()) {
                if let ty::Adt(adt_def, _) = self_ty.kind() {
                    let struct_path = tcx.def_path_str(adt_def.did());
                    if struct_path == "alloc::sync::Arc" || struct_path == "std::sync::Arc" {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Helper: Detects standard and async thread spawn APIs.
pub fn is_thread_spawn(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    let path = tcx.def_path_str(def_id);
    path.contains("std::thread::spawn") ||
    path.contains("tokio::spawn") ||
    path.contains("tokio::task::spawn") ||
    path.contains("tokio::task::spawn_blocking") ||
    path.contains("rayon::spawn")
}

/// Helper: Detects scoped thread spawns.
///
/// v0.5.3 (F9): the PRIMARY anchor is now the OUTER scope entry (`std::thread::scope`, etc.), not
/// the inner `Scope::spawn`. The spike (`plan/spike_f8_f9_root_cause.md`) proved `Scope::spawn` is
/// inlined out of `optimized_mir` in optimized builds (opt-level dependent, no single inner anchor
/// survives both modes), whereas the outer `scope` call survives at EVERY opt level. By capture
/// propagation the risky struct is already in the outer `|s| {…}` closure's upvars (a superset of
/// every inner spawned closure's captures), so the existing upvar extraction at the call-site Just
/// Works. The old inner-`Scope::spawn` matches are kept too — harmless, and they still fire in
/// debug/L2 builds where the inner call survives.
pub fn is_scoped_spawn(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    let path = tcx.def_path_str(def_id);
    // Outer scope entries (robust — survive every opt level).
    path.contains("std::thread::scope") ||
    path.contains("crossbeam_utils::thread::scope") ||
    path.contains("crossbeam::thread::scope") ||
    path.contains("rayon::scope") ||          // also covers rayon::scope_fifo
    // Inner Scope::spawn anchors (kept for debug/L2 where they survive; harmless otherwise).
    path.contains("std::thread::Scope::spawn") ||
    path.contains("crossbeam_utils::thread::Scope::spawn") ||
    path.contains("rayon::Scope::spawn") ||
    path.contains("rayon::ScopeFifo::spawn")
}

/// Helper: Detects channel send operations.
pub fn is_channel_send(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    let path = tcx.def_path_str(def_id);
    let is_send = path.ends_with("::send") || path.ends_with("::try_send") || path.ends_with("::send_timeout");
    is_send && (
        path.contains("mpsc::Sender") ||
        path.contains("mpsc::SyncSender") ||
        path.contains("mpsc::UnboundedSender") ||
        path.contains("crossbeam_channel::Sender") ||
        path.contains("flume::Sender") ||
        path.contains("oneshot::Sender")
    )
}

/// Helper: Detects thread_local! usage (.with, .with_borrow, etc).
pub fn is_thread_local_with(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    let path = tcx.def_path_str(def_id);
    let is_with = path.ends_with("::with") 
        || path.ends_with("::with_borrow") 
        || path.ends_with("::with_borrow_mut") 
        || path.ends_with("::try_with");
    is_with && path.contains("LocalKey")
}

// ============================================================================
// Lint Declaration (spike-only, will be merged into main lint for v0.3.0)
// ============================================================================

declare_lint! {
    /// ### What it does
    /// **DEBUG ONLY** — Emits diagnostic notes showing MIR usage analysis results
    /// for structs with concurrent primitives. Silent by default.
    /// Enable with `#[warn(linefault_mir_spike)]` for development/debugging.
    pub LINEFAULT_MIR_SPIKE,
    Allow,
    "v0.3.0 debug: MIR-based field usage analysis (silent by default)"
}

declare_lint_pass!(MirUsageSpike => [LINEFAULT_MIR_SPIKE]);

// ============================================================================
// Core MIR Analysis Functions
// ============================================================================

/// Collect basic blocks that are inside loops by detecting CFG back-edges.
///
/// A back-edge exists when a basic block jumps to a block that dominates it.
/// Any block reachable from a back-edge target (within the loop) is "in a loop."
///
/// Returns: HashMap<BasicBlock, loop_depth> for blocks inside loops.
fn detect_loop_blocks(body: &mir::Body<'_>) -> HashMap<BasicBlock, u32> {
    let dominators = body.basic_blocks.dominators();
    let mut loop_headers: HashMap<BasicBlock, u32> = HashMap::new();
    let mut block_loop_depth: HashMap<BasicBlock, u32> = HashMap::new();

    // Phase 1: Find all back-edges (successor dominates predecessor = loop header)
    for (bb, bb_data) in body.basic_blocks.iter_enumerated() {
        let successors: Vec<BasicBlock> = match &bb_data.terminator().kind {
            TerminatorKind::Goto { target } => vec![*target],
            TerminatorKind::SwitchInt { targets, .. } => {
                let mut succs: Vec<BasicBlock> = targets.all_targets().to_vec();
                succs.dedup();
                succs
            }
            TerminatorKind::FalseEdge { real_target, imaginary_target } => {
                vec![*real_target, *imaginary_target]
            }
            TerminatorKind::FalseUnwind { real_target, unwind: _ } => {
                vec![*real_target]
            }
            TerminatorKind::Call { target, unwind: _, .. } => {
                let mut succs = Vec::new();
                if let Some(t) = target {
                    succs.push(*t);
                }
                succs
            }
            TerminatorKind::Drop { target, unwind: _, .. } => vec![*target],
            TerminatorKind::Assert { target, unwind: _, .. } => vec![*target],
            _ => vec![],
        };

        for succ in successors {
            // Back-edge: successor dominates the current block
            if dominators.dominates(succ, bb) {
                *loop_headers.entry(succ).or_insert(0) += 1;
            }
        }
    }

    // Phase 2: Mark all blocks between header and back-edge source as "in loop"
    // Simple approach: BFS from each loop header, mark depth
    for (header, _) in &loop_headers {
        // Mark the header itself
        let depth = block_loop_depth.entry(*header).or_insert(0);
        *depth += 1;

        // Walk successors to find blocks in this loop
        let mut worklist = vec![*header];
        let mut visited = std::collections::HashSet::new();
        visited.insert(*header);

        while let Some(current) = worklist.pop() {
            let bb_data = &body.basic_blocks[current];
            let successors: Vec<BasicBlock> = match &bb_data.terminator().kind {
                TerminatorKind::Goto { target } => vec![*target],
                TerminatorKind::SwitchInt { targets, .. } => {
                    targets.all_targets().to_vec()
                }
                TerminatorKind::FalseEdge { real_target, imaginary_target } => {
                    vec![*real_target, *imaginary_target]
                }
                TerminatorKind::FalseUnwind { real_target, .. } => {
                    vec![*real_target]
                }
                TerminatorKind::Call { target, .. } => {
                    target.iter().copied().collect()
                }
                TerminatorKind::Drop { target, .. } => vec![*target],
                TerminatorKind::Assert { target, .. } => vec![*target],
                _ => vec![],
            };

            for succ in successors {
                // Don't go past the loop: only visit blocks dominated by the header
                if !visited.contains(&succ) && dominators.dominates(*header, succ) {
                    visited.insert(succ);
                    let depth = block_loop_depth.entry(succ).or_insert(0);
                    *depth += 1;
                    worklist.push(succ);
                }
            }
        }
    }

    block_loop_depth
}

/// Analyze a single MIR body for field accesses to a specific struct.
///
/// Walks every statement and terminator in the MIR body, examining Place
/// projections to detect reads/writes to fields of `target_def_id`.
///
/// This is the core of the spike — validates that Place projection chain
/// walking works correctly for field access detection.
fn analyze_mir_body_for_struct<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &mir::Body<'tcx>,
    target_def_id: DefId,
    loop_blocks: &HashMap<BasicBlock, u32>,
) -> HashMap<FieldKey, FieldUsageStats> {
    let mut field_stats: HashMap<FieldKey, FieldUsageStats> = HashMap::new();

    // Build a map of locals that are references to fields of our target struct.
    // In MIR, `self.field.fetch_add()` becomes:
    //   _3 = &(*_1).0           // Ref rvalue creating a temporary
    //   _4 = AtomicU64::fetch_add(move _3, ...)  // Call using the temporary
    // We need to trace _3 back to field index 0.
    let mut ref_to_field: HashMap<mir::Local, FieldKey> = HashMap::new();

    // First pass: scan all Assign statements to build ref_to_field map
    for bb_data in body.basic_blocks.iter() {
        for stmt in &bb_data.statements {
            if let mir::StatementKind::Assign(assign) = &stmt.kind {
                let (place, rvalue) = assign.as_ref();
                // Pattern: _N = &(*_self).field  OR  _N = &raw (*_self).field
                match rvalue {
                    mir::Rvalue::Ref(_, _, src_place) | mir::Rvalue::RawPtr(_, src_place) => {
                        if let Some(field_idx) = extract_struct_field_access(body, src_place, target_def_id) {
                            ref_to_field.insert(place.local, field_idx);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    // Second pass: score field accesses
    for (bb, bb_data) in body.basic_blocks.iter_enumerated() {
        let mut loop_depth = loop_blocks.get(&bb).copied().unwrap_or(0);

        // Iterator chain detection (plan Section 4, line 285-291):
        // In MIR, .iter().map().filter() becomes a loop calling Iterator::next.
        // If this block's terminator calls Iterator::next or IntoIterator::into_iter,
        // treat it as being inside a loop (minimum depth 1).
        if loop_depth == 0 {
            let term = bb_data.terminator();
            if let TerminatorKind::Call { func, .. } = &term.kind {
                if is_iterator_call(tcx, func) {
                    loop_depth = 1;
                }
            }
        }

        for stmt in &bb_data.statements {
            if let mir::StatementKind::Assign(assign) = &stmt.kind {
                let (place, rvalue) = assign.as_ref();
                // LHS write
                if let Some(field_idx) = extract_struct_field_access(body, place, target_def_id) {
                    let stats = field_stats.entry(field_idx).or_default();
                    stats.direct_writes += 1;
                    if loop_depth >= 1 { stats.loop_body_hits += 1; }
                    if loop_depth >= 2 { stats.nested_loop_hits += 1; }
                }
                // RHS read
                visit_rvalue_places_typed(body, rvalue, target_def_id, |field_idx| {
                    let stats = field_stats.entry(field_idx).or_default();
                    stats.direct_reads += 1;
                    if loop_depth >= 1 { stats.loop_body_hits += 1; }
                    if loop_depth >= 2 { stats.nested_loop_hits += 1; }
                });
            }
        }

        // Terminator: method calls
        let terminator = bb_data.terminator();
        if let TerminatorKind::Call { func, args, destination, .. } = &terminator.kind {
            // Destination write
            if let Some(field_idx) = extract_struct_field_access(body, destination, target_def_id) {
                let stats = field_stats.entry(field_idx).or_default();
                stats.direct_writes += 1;
                if loop_depth >= 1 { stats.loop_body_hits += 1; }
                if loop_depth >= 2 { stats.nested_loop_hits += 1; }
            }

            // Atomic method call detection — classify into reads vs writes (v0.4.1)
            if let Some(atomic_kind) = classify_atomic_call(tcx, func) {
                if let Some(first_arg) = args.first() {
                    if let mir::Operand::Move(place) | mir::Operand::Copy(place) = &first_arg.node {
                        let field_idx = extract_struct_field_access(body, place, target_def_id)
                            .or_else(|| ref_to_field.get(&place.local).copied());
                        if let Some(field_idx) = field_idx {
                            let stats = field_stats.entry(field_idx).or_default();
                            // Classify atomic ops into reads/writes for proper weighting
                            match atomic_kind {
                                AtomicOpKind::Read => stats.direct_reads += 1,
                                AtomicOpKind::Write => stats.direct_writes += 1,
                            }
                            stats.atomic_ops += 1; // Keep for diagnostic display
                            if loop_depth >= 1 { stats.loop_body_hits += 1; }
                            if loop_depth >= 2 { stats.nested_loop_hits += 1; }
                        }
                    }
                }
            }

            // Other args as reads
            for arg in args.iter().skip(1) {
                if let mir::Operand::Move(place) | mir::Operand::Copy(place) = &arg.node {
                    if let Some(field_idx) = extract_struct_field_access(body, place, target_def_id) {
                        let stats = field_stats.entry(field_idx).or_default();
                        stats.direct_reads += 1;
                        if loop_depth >= 1 { stats.loop_body_hits += 1; }
                    }
                }
            }
        }
    }

    field_stats
}

/// Type-aware field access extraction from a MIR Place.
///
/// Walks the projection chain and uses `body.local_decls` to verify that the
/// base type (after derefs) actually matches `target_def_id`. This prevents
/// false matches on unrelated structs' fields.
///
/// Handles patterns like:
///   `(*_1).0`  where _1: &MyStruct  → field index 0
///   `_1.0`     where _1: MyStruct   → field index 0
///   `((*_1) as VariantX).0` → variant X, field index 0
fn extract_struct_field_access<'tcx>(
    body: &mir::Body<'tcx>,
    place: &mir::Place<'tcx>,
    target_def_id: DefId,
) -> Option<FieldKey> {
    // Get the base local's type
    let mut current_ty = body.local_decls[place.local].ty;

    let mut last_field_on_target: Option<FieldKey> = None;
    let mut pending_variant: Option<u32> = None;

    for proj in place.projection.iter() {
        match proj {
            mir::ProjectionElem::Deref => {
                // Peel references/pointers: &T -> T, *const T -> T
                current_ty = match current_ty.kind() {
                    ty::Ref(_, inner, _) => *inner,
                    ty::RawPtr(inner, _) => *inner,
                    _ => current_ty,
                };
                // Deref may reveal the enum type; variant is set by Downcast before Field
            }
            mir::ProjectionElem::Field(field, field_ty) => {
                // Check if current_ty is our target struct/enum
                if let ty::Adt(adt_def, _) = current_ty.kind() {
                    if adt_def.did() == target_def_id {
                        last_field_on_target = Some((pending_variant, field.as_usize()));
                    }
                }
                pending_variant = None;
                current_ty = field_ty;
            }
            // v0.6.4 (F-A): Downcast pinpoints the variant within an enum.
            // Record it so the subsequent Field access is variant-aware.
            // Nested ADTs (e.g. accessing a field of an inner enum inside
            // our enum variant) are guarded by the target_def_id check above —
            // only the matching variant's own fields get recorded.
            mir::ProjectionElem::Downcast(_, vidx) => {
                pending_variant = Some(vidx.as_u32());
            }
            _ => {}
        }
    }

    last_field_on_target
}

/// Classify a MIR function operand as an atomic read, write, or non-atomic.
/// Replaces the old is_atomic_method_call() to enable proper read/write weighting.
fn classify_atomic_call<'tcx>(
    tcx: TyCtxt<'tcx>,
    func: &mir::Operand<'tcx>,
) -> Option<AtomicOpKind> {
    if let mir::Operand::Constant(constant) = func {
        if let ty::FnDef(def_id, _) = constant.const_.ty().kind() {
            let path = tcx.def_path_str(*def_id);
            // Atomic reads
            if path.contains("::load") {
                return Some(AtomicOpKind::Read);
            }
            // Atomic writes (stores and read-modify-write operations)
            if path.contains("fetch_add")
                || path.contains("fetch_sub")
                || path.contains("fetch_or")
                || path.contains("fetch_and")
                || path.contains("fetch_xor")
                || path.contains("::store")
                || path.contains("::swap")
                || path.contains("compare_exchange")
            {
                return Some(AtomicOpKind::Write);
            }
        }
    }
    None
}

/// Check if a MIR function call is an iterator method (Iterator::next,
/// IntoIterator::into_iter, or common adapter internals).
/// Plan Section 4 line 285-291: score iterator chains same as explicit loops.
fn is_iterator_call<'tcx>(
    tcx: TyCtxt<'tcx>,
    func: &mir::Operand<'tcx>,
) -> bool {
    if let mir::Operand::Constant(constant) = func {
        if let ty::FnDef(def_id, _) = constant.const_.ty().kind() {
            let path = tcx.def_path_str(*def_id);
            return path.contains("Iterator::next")
                || path.contains("IntoIterator::into_iter")
                || path.contains("Iterator::for_each")
                || path.contains("Iterator::fold")
                || path.contains("Iterator::map")
                || path.contains("Iterator::filter")
                || path.contains("Iterator::collect");
        }
    }
    false
}

/// Visit Place operands inside an Rvalue for read detection (type-aware).
fn visit_rvalue_places_typed<'tcx>(
    body: &mir::Body<'tcx>,
    rvalue: &mir::Rvalue<'tcx>,
    target_def_id: DefId,
    mut callback: impl FnMut(FieldKey),
) {
    let check = |place: &mir::Place<'tcx>, cb: &mut dyn FnMut(FieldKey)| {
        if let Some(idx) = extract_struct_field_access(body, place, target_def_id) {
            cb(idx);
        }
    };
    match rvalue {
        mir::Rvalue::Use(op)
        | mir::Rvalue::Repeat(op, _)
        | mir::Rvalue::Cast(_, op, _)
        | mir::Rvalue::UnaryOp(_, op) => {
            if let mir::Operand::Copy(p) | mir::Operand::Move(p) = op {
                check(p, &mut callback);
            }
        }
        mir::Rvalue::BinaryOp(_, operands) => {
            let (lhs, rhs) = operands.as_ref();
            for op in [lhs, rhs] {
                if let mir::Operand::Copy(p) | mir::Operand::Move(p) = op {
                    check(p, &mut callback);
                }
            }
        }
        mir::Rvalue::Ref(_, _, p) | mir::Rvalue::RawPtr(_, p) => {
            check(p, &mut callback);
        }
        mir::Rvalue::Aggregate(_, operands) => {
            for op in operands.iter() {
                if let mir::Operand::Copy(p) | mir::Operand::Move(p) = op {
                    check(p, &mut callback);
                }
            }
        }
        _ => {}
    }
}

// ============================================================================
// Main Entry Point — Called from LateLintPass::check_item
// ============================================================================

/// Analyze a specific list of methods (inherent + trait + wrapper) for field usage patterns.
pub fn analyze_struct_usage_from_methods<'tcx>(
    cx: &LateContext<'tcx>,
    struct_def_id: DefId,
    method_def_ids: &[DefId],
) -> StructUsageReport {
    let tcx = cx.tcx;
    let mut report = StructUsageReport::default();

    for &method_def_id in method_def_ids {
        let method_name = tcx.def_path_str(method_def_id);

            let body = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                tcx.optimized_mir(method_def_id)
            })) {
                Ok(body) => body,
                Err(_) => {
                    report.errors.push(format!("MIR error: {}", method_name));
                    continue;
                }
            };

            report.methods_analyzed.push(method_name);

            // Detect #[inline(always)] — plan Section 4: hot_path_hits replacement
            let is_inline_always = if let Some(local_id) = method_def_id.as_local() {
                let hir_id = tcx.local_def_id_to_hir_id(local_id);
                let attrs = tcx.hir_attrs(hir_id);
                attrs.iter().any(|attr| {
                    if attr.has_name(rustc_span::sym::inline) {
                        attr.meta_item_list().is_some_and(|items| {
                            items.iter().any(|item| item.has_name(rustc_span::sym::always))
                        })
                    } else {
                        false
                    }
                })
            } else {
                false
            };

            let loop_blocks = detect_loop_blocks(body);
            let method_stats = analyze_mir_body_for_struct(
                tcx, body, struct_def_id, &loop_blocks,
            );

            // Merge per-method stats into report
            for (field_idx, stats) in method_stats {
                let entry = report.field_stats.entry(field_idx).or_default();
                entry.direct_reads += stats.direct_reads;
                entry.direct_writes += stats.direct_writes;
                entry.atomic_ops += stats.atomic_ops;
                entry.loop_body_hits += stats.loop_body_hits;
                entry.nested_loop_hits += stats.nested_loop_hits;
                entry.method_count += 1;
                // #[inline(always)] = developer's hot path signal
                if is_inline_always {
                    entry.in_inline_always += stats.direct_reads
                        + stats.direct_writes + stats.atomic_ops;
                }
            }
        }

    report
}

// ============================================================================
// Confidence Scoring (corrected plan Section 4)
// ============================================================================

/// Compute per-field usage score from FieldUsageStats.
///
/// v0.4.1 formula (read/write calibration):
///   base = reads * 0.1 + writes * 1.0 + in_inline_always * 2.0
///   field_score = base * loop_factor * class_discount
///
/// Reads are discounted (0.1x) because on x86 TSO, reads keep cache lines
/// in Shared state (no invalidation). Writes are the primary false-sharing
/// driver (1.0x) as they invalidate the line across all cores.
///
/// Atomic ops are no longer a separate bucket — they are pre-classified
/// into reads (load) or writes (store/fetch_add/etc.) during MIR analysis.
pub fn compute_field_score(stats: &FieldUsageStats, class: ConcurrencyClass) -> u64 {
    let base = (stats.direct_reads as f64 * 0.1)
        + (stats.direct_writes as f64 * 1.0)
        + (stats.in_inline_always as f64 * 2.0);
    // Apply loop weight: depth 1 = *10, depth 2 = *100
    let loop_factor = if stats.nested_loop_hits > 0 {
        (LOOP_BASE_WEIGHT as u64).pow(2).min(10000) as f64
    } else if stats.loop_body_hits > 0 {
        LOOP_BASE_WEIGHT as f64
    } else {
        1.0
    };
    // Apply ConcurrencyClass discount (NeverShareable=0, InitOnceSync=0.5, Normal=1.0)
    let discount = class.discount();
    // F4 (v0.5.2, decision: keep-as-is + document): the `as u64` cast floors any
    // sub-1.0 score to 0. A read-only field accessed < 10 times outside any loop
    // (base = reads * 0.1 < 1.0) therefore scores 0 *by design* — cold read-only
    // access is low-signal (reads keep cache lines Shared on x86 TSO; no invalidation).
    // Inside a loop the *10 / *100 loop_factor rescues it, so hot read-only fields still
    // score. This is a second, intentional floor on top of the 0.1x read-discount, NOT a
    // bug. If read-heavy false-negatives ever become a real problem, switch to f64 scoring
    // end-to-end or `.round()` in a dedicated release (interacts with the F2 usage==0
    // suppression path — verify together). See plan/planv0.5.1_and_v0.5.2.md Phase B1.
    (base * loop_factor * discount) as u64
}

/// Compute combined confidence level from structural + usage scores.
/// Formula from corrected plan:
///   raw = structural_score + log10(max(usage_score, 1) + 1) * 25
///   (Note: +1 inside log10 to fix edge case where usage_score=1 equals 0)
///
/// Thresholds (v0.4.6 I5 — inclusive lower bounds, `>=`):
///   [0,25) = LOW, [25,50) = MEDIUM, [50,75) = HIGH, [75,∞) = VERY_HIGH
pub fn compute_confidence(structural_score: u32, usage_score: u64, is_init_once_sync: bool) -> (ConfidenceLevel, f64) {
    // log10(max(usage_score,1) + 1) * 25 — review fix for usage_score=1 edge case
    let usage_component = (((usage_score.max(1) + 1) as f64).log10()) * 25.0;
    let mut raw = structural_score as f64 + usage_component;

    if is_init_once_sync {
        raw *= 0.5;
    }



    let level = if raw >= 75.0 {
        ConfidenceLevel::VeryHigh
    } else if raw >= 50.0 {
        ConfidenceLevel::High
    } else if raw >= 25.0 {
        ConfidenceLevel::Medium
    } else {
        ConfidenceLevel::Low
    };

    (level, raw)
}

/// Compute total usage score for a set of co-located fields.
/// Plan: usage_score = sum of field_score for all co-located fields
///
/// v0.4.1: Now accepts per-field ConcurrencyClass map to apply
/// type-aware discounts (NeverShareable=0, InitOnceSync=0.5x).
///
/// v0.6.4 (F-A): variant filters field_stats to only this enum variant's
/// fields. Structs pass `None`.
pub fn compute_usage_score(
    report: &StructUsageReport,
    field_indices: &[usize],
    field_classes: &HashMap<usize, ConcurrencyClass>,
    variant: Option<u32>,
) -> u64 {
    field_indices.iter()
        .filter_map(|idx| {
            let key = (variant, *idx);
            let stats = report.field_stats.get(&key)?;
            let class = field_classes.get(idx).copied().unwrap_or(ConcurrencyClass::Normal);
            Some(compute_field_score(stats, class))
        })
        .sum()
}

// ============================================================================
// LateLintPass Implementation (Spike — emits diagnostic notes)
// ============================================================================

impl<'tcx> LateLintPass<'tcx> for MirUsageSpike {
    fn check_item(&mut self, cx: &LateContext<'tcx>, item: &'tcx rustc_hir::Item<'tcx>) {
        // Only process structs (enums later)
        let _hir_generics = match &item.kind {
            rustc_hir::ItemKind::Struct(_, g, _) => g,
            _ => return,
        };

        let def_id = item.owner_id.to_def_id();

        // Quick check: does this struct have any non-Freeze fields?
        // (Same filter as existing linefault lint — only analyze concurrent structs)
        let ty = cx.tcx.type_of(def_id).instantiate_identity();
        if ty.is_freeze(cx.tcx, ty::TypingEnv::fully_monomorphized()) {
            return; // All fields are Freeze, no concurrency risk
        }

        let inherent_impls = cx.tcx.inherent_impls(def_id);
        let mut methods = Vec::new();
        for &impl_id in inherent_impls {
            for item in cx.tcx.associated_items(impl_id).in_definition_order() {
                if matches!(item.kind, rustc_middle::ty::AssocKind::Fn { .. }) {
                    methods.push(item.def_id);
                }
            }
        }

        // Run the MIR usage analysis
        let report = analyze_struct_usage_from_methods(cx, def_id, &methods);

        // Emit diagnostic notes with results (spike output)
        if report.field_stats.is_empty() && report.errors.is_empty() {
            return; // No interesting data
        }

        let struct_name = cx.tcx.def_path_str(def_id);

        // Build the diagnostic message
        let mut msg = format!(
            "[MIR-SPIKE] Struct `{}`: analyzed {} impl methods",
            struct_name,
            report.methods_analyzed.len()
        );

        if !report.errors.is_empty() {
            msg.push_str(&format!(" ({} errors)", report.errors.len()));
        }

        clippy_utils::diagnostics::span_lint_and_then(
            cx,
            LINEFAULT_MIR_SPIKE,
            item.span,
            msg,
            |diag| {
                // Report field stats
                let mut sorted_fields: Vec<_> = report.field_stats.iter().collect();
                sorted_fields.sort_by_key(|(idx, _)| *idx);

                for ((variant, field_idx), stats) in sorted_fields {
                    let label = match variant {
                        Some(v) => format!("variant[{}].{}", v, field_idx),
                        None => format!("field[{}]", field_idx),
                    };
                    diag.note(format!(
                        "{}: reads={}, writes={}, atomic_ops={}, loop_hits={}, nested_loop_hits={}, methods={}",
                        label,
                        stats.direct_reads,
                        stats.direct_writes,
                        stats.atomic_ops,
                        stats.loop_body_hits,
                        stats.nested_loop_hits,
                        stats.method_count,
                    ));
                }

                // Report methods analyzed
                for method in &report.methods_analyzed {
                    diag.note(format!("analyzed: {}", method));
                }

                // Report errors
                for err in &report.errors {
                    diag.warn(format!("spike error: {}", err));
                }
            },
        );
    }
}
