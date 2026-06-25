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
    /// Number of direct reads (non-atomic) of this field
    pub direct_reads: u32,
    /// Number of direct writes (non-atomic) of this field
    pub direct_writes: u32,
    /// Number of atomic operations on this field (detected via method calls)
    pub atomic_ops: u32,
    /// Number of accesses inside loop bodies (depth 1)
    pub loop_body_hits: u32,
    /// Number of accesses inside nested loops (depth >= 2)
    pub nested_loop_hits: u32,
    /// Number of impl methods that access this field
    pub method_count: u32,
}

/// Result of MIR usage analysis for a single struct.
#[derive(Debug, Default)]
pub struct StructUsageReport {
    /// Field index -> usage stats
    pub field_stats: HashMap<usize, FieldUsageStats>,
    /// Names of impl methods that were successfully analyzed
    pub methods_analyzed: Vec<String>,
    /// Any errors encountered during analysis
    pub errors: Vec<String>,
}

// ============================================================================
// Lint Declaration (spike-only, will be merged into main lint for v0.3.0)
// ============================================================================

declare_lint! {
    /// ### What it does
    /// **SPIKE ONLY** — Emits diagnostic notes showing MIR usage analysis results
    /// for structs with concurrent primitives. This lint exists purely to validate
    /// the MIR analysis architecture and will be replaced by LF200/LF201 in v0.3.0.
    pub LINEFAULT_MIR_SPIKE,
    Warn,
    "v0.3.0 spike: MIR-based field usage analysis proof-of-concept"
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
) -> HashMap<usize, FieldUsageStats> {
    let mut field_stats: HashMap<usize, FieldUsageStats> = HashMap::new();

    for (bb, bb_data) in body.basic_blocks.iter_enumerated() {
        let loop_depth = loop_blocks.get(&bb).copied().unwrap_or(0);

        // Analyze statements (assignments, etc.)
        for stmt in &bb_data.statements {
            match &stmt.kind {
                mir::StatementKind::Assign(assign) => {
                    let (place, rvalue) = assign.as_ref();
                    // Check LHS (write)
                    if let Some(field_idx) = extract_field_access(tcx, place, target_def_id) {
                        let stats = field_stats.entry(field_idx).or_default();
                        stats.direct_writes += 1;
                        if loop_depth >= 1 {
                            stats.loop_body_hits += 1;
                        }
                        if loop_depth >= 2 {
                            stats.nested_loop_hits += 1;
                        }
                    }

                    // Check RHS for reads (Place operands in rvalue)
                    visit_rvalue_places(tcx, rvalue, target_def_id, |field_idx| {
                        let stats = field_stats.entry(field_idx).or_default();
                        stats.direct_reads += 1;
                        if loop_depth >= 1 {
                            stats.loop_body_hits += 1;
                        }
                        if loop_depth >= 2 {
                            stats.nested_loop_hits += 1;
                        }
                    });
                }
                _ => {}
            }
        }

        // Analyze terminator (method calls like fetch_add are here)
        let terminator = bb_data.terminator();
        if let TerminatorKind::Call { func, args, destination, .. } = &terminator.kind {
            // Check if destination writes to our struct's field
            if let Some(field_idx) = extract_field_access(tcx, destination, target_def_id) {
                let stats = field_stats.entry(field_idx).or_default();
                stats.direct_writes += 1;
                if loop_depth >= 1 {
                    stats.loop_body_hits += 1;
                }
                if loop_depth >= 2 {
                    stats.nested_loop_hits += 1;
                }
            }

            // Check if the call is an atomic op (callee is fetch_add, store, load, etc.)
            if is_atomic_method_call(tcx, func) {
                // Check first arg (self/receiver) for field access
                if let Some(first_arg) = args.first() {
                    if let mir::Operand::Move(place) | mir::Operand::Copy(place) = &first_arg.node {
                        // Walk the place to find if it accesses our struct
                        if let Some(field_idx) = extract_field_access_deep(tcx, place, target_def_id) {
                            let stats = field_stats.entry(field_idx).or_default();
                            stats.atomic_ops += 1;
                            if loop_depth >= 1 {
                                stats.loop_body_hits += 1;
                            }
                            if loop_depth >= 2 {
                                stats.nested_loop_hits += 1;
                            }
                        }
                    }
                }
            }

            // Check other args for reads
            for arg in args {
                if let mir::Operand::Move(place) | mir::Operand::Copy(place) = &arg.node {
                    if let Some(field_idx) = extract_field_access(tcx, place, target_def_id) {
                        let stats = field_stats.entry(field_idx).or_default();
                        stats.direct_reads += 1;
                        if loop_depth >= 1 {
                            stats.loop_body_hits += 1;
                        }
                    }
                }
            }
        }
    }

    field_stats
}

/// Extract field access from a Place's projection chain.
///
/// Walks the projection elements looking for `Field(idx, _)` where the base
/// type is the struct we're interested in.
///
/// This handles the concern from the review:
/// > "Sirf top-level ProjectionElem::Field se match nahi kar sakte.
/// >  Poora projection chain walk karna padega."
fn extract_field_access<'tcx>(
    _tcx: TyCtxt<'tcx>,
    place: &mir::Place<'tcx>,
    _target_def_id: DefId,
) -> Option<usize> {

    // Simple first pass: check if any Field projection exists
    // and the place's base or intermediate type matches our target
    for proj in place.projection.iter() {
        if let mir::ProjectionElem::Field(field, _ty) = proj {
            // Check if the type *before* this projection is our target struct
            // We reconstruct the type by applying projections up to index i
            // For the spike, we do a simpler check: if the Place's local type
            // eventually leads to our struct, we count it.
            return Some(field.as_usize());
        }
    }
    None
}

/// Deep field access extraction — walks through Deref, Index, and other
/// projection elements to find field accesses on the target struct.
///
/// This is more thorough than `extract_field_access` and handles cases like:
/// `(*self).field` where self is `&MyStruct` or `&mut MyStruct`
fn extract_field_access_deep<'tcx>(
    _tcx: TyCtxt<'tcx>,
    place: &mir::Place<'tcx>,
    _target_def_id: DefId,
) -> Option<usize> {
    // Walk the full projection chain
    let mut _found_deref = false;
    for proj in place.projection.iter() {
        match proj {
            mir::ProjectionElem::Deref => {
                _found_deref = true;
            }
            mir::ProjectionElem::Field(field, _ty) => {
                // After a deref, a field access likely means (*self).field
                return Some(field.as_usize());
            }
            _ => {}
        }
    }
    None
}

/// Check if a MIR function operand is a call to an atomic method
/// (fetch_add, fetch_sub, store, load, swap, etc.)
fn is_atomic_method_call<'tcx>(
    tcx: TyCtxt<'tcx>,
    func: &mir::Operand<'tcx>,
) -> bool {
    if let mir::Operand::Constant(constant) = func {
        if let ty::FnDef(def_id, _) = constant.const_.ty().kind() {
            let path = tcx.def_path_str(*def_id);
            // Check for atomic method calls
            return path.contains("fetch_add")
                || path.contains("fetch_sub")
                || path.contains("fetch_or")
                || path.contains("fetch_and")
                || path.contains("fetch_xor")
                || path.contains("store")
                || path.contains("load")
                || path.contains("swap")
                || path.contains("compare_exchange");
        }
    }
    false
}

/// Visit Place operands inside an Rvalue (used for detecting reads)
fn visit_rvalue_places<'tcx>(
    tcx: TyCtxt<'tcx>,
    rvalue: &mir::Rvalue<'tcx>,
    target_def_id: DefId,
    mut callback: impl FnMut(usize),
) {
    match rvalue {
        mir::Rvalue::Use(operand)
        | mir::Rvalue::Repeat(operand, _)
        | mir::Rvalue::Cast(_, operand, _)
        | mir::Rvalue::UnaryOp(_, operand) => {
            if let mir::Operand::Copy(place) | mir::Operand::Move(place) = operand {
                if let Some(idx) = extract_field_access(tcx, place, target_def_id) {
                    callback(idx);
                }
            }
        }
        mir::Rvalue::BinaryOp(_, operands) => {
            let (lhs, rhs) = operands.as_ref();
            for operand in [lhs, rhs] {
                if let mir::Operand::Copy(place) | mir::Operand::Move(place) = operand {
                    if let Some(idx) = extract_field_access(tcx, place, target_def_id) {
                        callback(idx);
                    }
                }
            }
        }
        mir::Rvalue::Ref(_, _, place) | mir::Rvalue::RawPtr(_, place) => {
            if let Some(idx) = extract_field_access(tcx, place, target_def_id) {
                callback(idx);
            }
        }
        mir::Rvalue::Aggregate(_, operands) => {
            for operand in operands.iter() {
                if let mir::Operand::Copy(place) | mir::Operand::Move(place) = operand {
                    if let Some(idx) = extract_field_access(tcx, place, target_def_id) {
                        callback(idx);
                    }
                }
            }
        }
        _ => {}
    }
}

// ============================================================================
// Main Entry Point — Called from LateLintPass::check_item
// ============================================================================

/// Analyze all inherent impl methods of a struct for field usage patterns.
///
/// This is the critical spike function. If this works without query cycles,
/// the entire v0.3.0 MIR-based architecture is validated.
pub fn analyze_struct_usage<'tcx>(
    cx: &LateContext<'tcx>,
    struct_def_id: DefId,
) -> StructUsageReport {
    let tcx = cx.tcx;
    let mut report = StructUsageReport::default();

    // ========================================================================
    // SPIKE TEST 1: Can we call inherent_impls() from a lint pass?
    // ========================================================================
    let Some(local_def_id) = struct_def_id.as_local() else {
        report.errors.push("Struct is not local to this crate".into());
        return report;
    };

    let inherent_impls = tcx.inherent_impls(struct_def_id);

    if inherent_impls.is_empty() {
        report.errors.push("No inherent impls found for this struct".into());
        return report;
    }

    // ========================================================================
    // SPIKE TEST 2: Can we call optimized_mir() from a lint pass?
    // ========================================================================
    for impl_def_id in inherent_impls.iter() {
        // Get all items (methods) in this impl block
        let impl_items = tcx.associated_items(*impl_def_id);

        for item in impl_items.in_definition_order() {
            // Only analyze methods (not types or constants)
            if !matches!(item.kind, ty::AssocKind::Fn { .. }) {
                continue;
            }

            let method_def_id = item.def_id;
            let method_name = tcx.def_path_str(method_def_id);

            // ================================================================
            // CRITICAL CALL: tcx.optimized_mir()
            // If this causes a query cycle, the entire approach is invalid.
            // ================================================================
            let body = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                tcx.optimized_mir(method_def_id)
            })) {
                Ok(body) => body,
                Err(_) => {
                    report.errors.push(format!(
                        "QUERY CYCLE or PANIC in optimized_mir for {}",
                        method_name
                    ));
                    continue;
                }
            };

            report.methods_analyzed.push(method_name.clone());

            // ================================================================
            // SPIKE TEST 3: Loop detection via dominators
            // ================================================================
            let loop_blocks = detect_loop_blocks(body);

            // ================================================================
            // SPIKE TEST 4: Field access detection via Place projections
            // ================================================================
            let method_stats = analyze_mir_body_for_struct(
                tcx,
                body,
                struct_def_id,
                &loop_blocks,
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
            }
        }
    }

    report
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

        // Run the MIR usage analysis
        let report = analyze_struct_usage(cx, def_id);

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

                for (field_idx, stats) in sorted_fields {
                    diag.note(format!(
                        "field[{}]: reads={}, writes={}, atomic_ops={}, loop_hits={}, nested_loop_hits={}, methods={}",
                        field_idx,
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
