#![feature(rustc_private)]
#![warn(unused_extern_crates)]

dylint_linting::dylint_library!();

extern crate rustc_hir;
extern crate rustc_lint;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;
extern crate rustc_abi;
extern crate rustc_errors;

pub mod config;
pub mod memory_ordering;
pub mod mir_usage;
pub mod utils;

use rustc_lint::LateLintPass;
use rustc_middle::ty;
use rustc_middle::ty::layout::LayoutOf;
use rustc_session::{declare_lint, impl_lint_pass};
use rustc_span::Span;

declare_lint! {
    /// ### What it does
    /// Detects potential cache-line false sharing risks in concurrent structs (between two primitives).
    pub LINEFAULT,
    Warn,
    "detects cache-line false sharing risk in concurrent structs"
}

declare_lint! {
    /// ### What it does
    /// Detects cache-line false sharing risk between a concurrency primitive and any other data field.
    pub LINEFAULT_GUARDED_DATA,
    Allow,
    "detects cache-line false sharing risk between a primitive and a non-primitive field"
}

declare_lint! {
    /// ### What it does
    /// Detects cache-line false sharing risk within arrays of concurrent primitives.
    pub LINEFAULT_ARRAY_SHARDING,
    Warn,
    "detects cache-line false sharing risk within arrays of concurrent primitives"
}

declare_lint! {
    /// ### What it does
    /// Detects concurrency primitives inside `#[repr(packed)]` — soundness risk.
    pub LINEFAULT_PACKED_ATOMIC,
    Deny,
    "detects concurrency primitives inside a #[repr(packed)] type, risking misaligned atomic access"
}

declare_lint! {
    /// ### What it does
    /// [LF200] Usage-aware false sharing detection.
    /// Combines structural layout analysis with MIR-based field usage scoring.
    /// **Usage-gated (v0.6.2):** fires only when the co-located fields have an
    /// observed intra-crate usage signal (`usage_score > 0`) AND confidence
    /// >= the configured `min_confidence` (default `LOW`). A struct with zero
    /// observed access is structural-only risk and is reported as LF201 instead.
    pub LINEFAULT_LF200,
    Warn,
    "usage-aware false sharing: co-located concurrent fields with verified access patterns"
}

declare_lint! {
    /// ### What it does
    /// [LF201] Low-confidence structural false sharing hint.
    /// Emitted when structural analysis detects co-located concurrent fields but
    /// there is no observed intra-crate usage (`usage_score == 0`) or confidence
    /// is below `min_confidence` (default `LOW`). Distinct from LF200 so it can be
    /// allowed separately; it is `Warn` by default so structural-only risk is still
    /// surfaced, just honestly labeled as low-confidence.
    pub LINEFAULT_LF201,
    Warn,
    "low-confidence structural false sharing hint (no usage signal)"
}

declare_lint! {
    /// ### What it does
    /// [LF202] Confirmed cross-thread false sharing via Arc::clone + thread::spawn.
    pub LINEFAULT_LF202,
    Warn,
    "confirmed cross-thread false sharing via Arc::clone + thread::spawn"
}

declare_lint! {
    /// ### What it does
    /// [LF203] Confirmed cross-thread false sharing via scoped-thread reference capture.
    pub LINEFAULT_LF203,
    Warn,
    "confirmed cross-thread false sharing via scoped-thread reference capture"
}

declare_lint! {
    /// **What it does:** Detects false sharing risks in generic structs where const generics govern layout padding or sizing.
    pub LINEFAULT_LF204,
    Warn,
    "Usage-aware false sharing risk in const generic layouts"
}

pub struct StructRiskInfo {
    pub item_span: Span,
    pub struct_name: String,
    pub struct_align: u64,
    pub cache_line_size: u64,
    pub total_structural: u32,
    pub sharing: mir_usage::SharingEvidence,
    pub hit_nesting_limit: bool,
    pub has_const_generic: bool,
    pub valid_primitives: Vec<(usize, String, u64, rustc_span::Span, bool)>,
    pub field_classes: std::collections::HashMap<usize, mir_usage::ConcurrencyClass>,
    // v0.6.4 (F-A): None for structs, Some(variant_idx) for enum variants.
    pub variant_idx: Option<u32>,
}

pub struct Linefault {
    pub confirmed_types: std::collections::HashMap<rustc_span::def_id::DefId, mir_usage::ConfirmedEvidence>,
    // v0.4.6 (I2): value is a Vec so a single DefId can hold multiple risky entries.
    // Enum types push one entry per risky variant; structs push exactly one. Pehle ye
    // plain StructRiskInfo tha, jisse multi-variant enum mein sirf aakhri variant bachta tha.
    pub risky_structs: std::collections::HashMap<rustc_span::def_id::DefId, Vec<StructRiskInfo>>,
    pub wrapper_graph: std::collections::HashMap<rustc_span::def_id::DefId, std::collections::HashSet<rustc_span::def_id::DefId>>,
    pub max_nesting_depth: usize,
    pub thread_local_types: std::collections::HashSet<rustc_span::def_id::DefId>,
}

impl Default for Linefault {
    fn default() -> Self {
        let config = config::LinefaultConfig::load();
        Self {
            confirmed_types: std::collections::HashMap::new(),
            risky_structs: std::collections::HashMap::new(),
            wrapper_graph: std::collections::HashMap::new(),
            max_nesting_depth: config.max_nesting_depth,
            thread_local_types: std::collections::HashSet::new(),
        }
    }
}

impl_lint_pass!(Linefault => [
    LINEFAULT, LINEFAULT_GUARDED_DATA, LINEFAULT_ARRAY_SHARDING, LINEFAULT_PACKED_ATOMIC,
    LINEFAULT_LF200, LINEFAULT_LF201, LINEFAULT_LF202, LINEFAULT_LF203, LINEFAULT_LF204
]);

#[unsafe(no_mangle)]
pub fn register_lints(_sess: &rustc_session::Session, lint_store: &mut rustc_lint::LintStore) {
    lint_store.register_lints(&[
        &LINEFAULT, &LINEFAULT_GUARDED_DATA, &LINEFAULT_ARRAY_SHARDING, &LINEFAULT_PACKED_ATOMIC,
        &LINEFAULT_LF200, &LINEFAULT_LF201, &LINEFAULT_LF202, &LINEFAULT_LF203, &LINEFAULT_LF204,
        &memory_ordering::LINEFAULT_MEMORY_ORDERING,
        &mir_usage::LINEFAULT_MIR_SPIKE,
    ]);
    lint_store.register_late_pass(|_| Box::new(Linefault::default()));
    lint_store.register_late_pass(|_| Box::new(memory_ordering::MemoryOrdering));
    lint_store.register_late_pass(|_| Box::new(mir_usage::MirUsageSpike));
}

fn get_cache_line_size(arch: &str) -> u64 {
    match arch {
        "x86_64" | "aarch64" | "powerpc64le" | "powerpc64" => 128,
        "arm" | "mips" | "mips64" | "sparc" | "sparcv9" | "hexagon" => 32,
        "m68k" => 16,
        "s390x" => 256,
        _ => 64,
    }
}

fn get_primitives_recursive<'tcx>(
    cx: &rustc_lint::LateContext<'tcx>,
    ty: ty::Ty<'tcx>,
    base_offset: u64,
    name_prefix: String,
    span: Span,
    depends_on_t: bool,
    visited: &mut std::collections::HashSet<rustc_span::def_id::DefId>,
    depth: usize,
    max_nesting_depth: usize,
    hit_nesting_limit: &mut bool,
) -> Vec<(usize, String, u64, Span, bool)> {
    if depth > max_nesting_depth {
        *hit_nesting_limit = true;
        return vec![(0, name_prefix, base_offset, span, depends_on_t)];
    }

    if ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
        return vec![];
    }

    let layout = match cx.layout_of(ty) {
        Ok(l) => l,
        Err(_) => return vec![(0, name_prefix, base_offset, span, depends_on_t)],
    };

    let mut results = Vec::new();

    if let ty::Adt(adt_def, args) = ty.kind() {
        let def_id = adt_def.did();
        if !visited.insert(def_id) {
            return vec![];
        }

        // Priority 1 Fix: Stop recursing into external ADTs (std, core, parking_lot).
        // This treats them as leaf primitives and prevents leaking internal fields like `.v` or `futex`.
        if !def_id.is_local() {
            // Universal Fix: If a type does not implement `Sync`, it cannot safely be shared across threads.
            // Therefore, it cannot be a concurrent synchronization primitive causing false sharing.
            // This natively filters out `Cell`, `RefCell`, `Rc`, `OnceCell`, and `UnsafeCell` (and custom user equivalents)
            // without relying on brittle hardcoded path strings.
            if let Some(sync_trait) = cx.tcx.lang_items().sync_trait() {
                if !clippy_utils::ty::implements_trait(cx, ty, sync_trait, &[]) {
                    visited.remove(&def_id);
                    return vec![];
                }
            }
            visited.remove(&def_id);
            return vec![(0, name_prefix, base_offset, span, depends_on_t)];
        }


        if adt_def.is_struct() {
            let variant = adt_def.non_enum_variant();
            let mut found_any = false;
            
            for (f_idx, field) in variant.fields.iter().enumerate() {
                let field_ty = field.ty(cx.tcx, args);
                if !field_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                    found_any = true;
                    let field_offset = layout.fields.offset(f_idx).bytes();
                    
                    let new_offset = base_offset + field_offset;
                    let new_name = format!("{}.{}", name_prefix, field.name);
                    results.extend(get_primitives_recursive(
                        cx, field_ty, new_offset, new_name, span, depends_on_t, visited, depth + 1, max_nesting_depth, hit_nesting_limit
                    ));
                }
            }
            
            if !found_any {
                results.push((0, name_prefix, base_offset, span, depends_on_t));
            }
        } else {
            results.push((0, name_prefix, base_offset, span, depends_on_t));
        }

        visited.remove(&def_id);
    } else if let ty::Tuple(tys) = ty.kind() {
        for (f_idx, field_ty) in tys.iter().enumerate() {
            if !field_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                let field_offset = layout.fields.offset(f_idx).bytes();
                let new_offset = base_offset + field_offset;
                let new_name = format!("{}.{}", name_prefix, f_idx);
                results.extend(get_primitives_recursive(
                    cx, field_ty, new_offset, new_name, span, depends_on_t, visited, depth + 1, max_nesting_depth, hit_nesting_limit
                ));
            }
        }
    } else if let ty::Array(_elem_ty, len) = ty.kind() {
        // If it's an array of non-Freeze elements, treat it as multiple primitives
        // so that `valid_primitives.len() >= 2` correctly identifies it as a clustered group.
        let array_len = len.try_to_target_usize(cx.tcx).unwrap_or(2);
        if array_len >= 2 {
            results.push((0, format!("{}[0]", name_prefix), base_offset, span, depends_on_t));
            results.push((0, format!("{}[1..]", name_prefix), base_offset, span, depends_on_t));
        } else {
            results.push((0, name_prefix, base_offset, span, depends_on_t));
        }
    } else {
        results.push((0, name_prefix, base_offset, span, depends_on_t));
    }

    results
}

fn adt_has_sync_rescue(tcx: rustc_middle::ty::TyCtxt<'_>, adt_def_id: rustc_hir::def_id::DefId) -> bool {
    let Some(sync_trait) = tcx.lang_items().sync_trait() else {
        return false;
    };

    tcx.all_impls(sync_trait).any(|impl_def_id| {
        matches!(
            tcx.type_of(impl_def_id).skip_binder().kind(),
            rustc_middle::ty::Adt(def, _) if def.did() == adt_def_id
        )
    })
}

fn is_cell_or_refcell(tcx: rustc_middle::ty::TyCtxt<'_>, def_id: rustc_hir::def_id::DefId) -> bool {
    matches!(
        tcx.def_path_str(def_id).as_str(),
        "core::cell::Cell" | "std::cell::Cell"
            | "core::cell::RefCell" | "std::cell::RefCell"
            | "alloc::rc::Rc" | "std::rc::Rc"
    )
}

fn field_is_definitely_not_sync<'tcx>(tcx: rustc_middle::ty::TyCtxt<'tcx>, ty: rustc_middle::ty::Ty<'tcx>) -> bool {
    match ty.kind() {
        rustc_middle::ty::Adt(def, _) if is_cell_or_refcell(tcx, def.did()) => true,
        rustc_middle::ty::Adt(def, args) => {
            if adt_has_sync_rescue(tcx, def.did()) {
                false
            } else {
                def.all_fields().any(|f| field_is_definitely_not_sync(tcx, f.ty(tcx, args)))
            }
        }
        rustc_middle::ty::Array(elem_ty, _) | rustc_middle::ty::Slice(elem_ty) => {
            field_is_definitely_not_sync(tcx, *elem_ty)
        }
        rustc_middle::ty::Tuple(tys) => tys.iter().any(|t| field_is_definitely_not_sync(tcx, t)),
        _ => false,
    }
}


fn check_packed_atomic<'tcx>(
    cx: &rustc_lint::LateContext<'tcx>,
    item_span: Span,
    def_id: rustc_span::def_id::DefId,
    ty: ty::Ty<'tcx>,
    args: ty::GenericArgsRef<'tcx>,
) {
    let adt_def = cx.tcx.adt_def(def_id);
    let Some(pack_align) = adt_def.repr().pack else { return; };

    let mut offenders: Vec<String> = Vec::new();

    if let rustc_middle::ty::Adt(def, _) = ty.kind() {
        for field in def.all_fields() {
            let field_ty = field.ty(cx.tcx, args);
            if !field_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                offenders.push(field.name.to_string());
            }
        }
    }

    if !offenders.is_empty() {
        let names = offenders.iter().map(|n| format!("`{}`", n)).collect::<Vec<_>>().join(", ");
        let msg = format!(
            "Type is `#[repr(packed({}))]` and contains concurrency primitive field(s) {}. Packed layout strips natural alignment, which can produce misaligned atomic operations — this is a soundness risk, not just a performance one.",
            pack_align.bytes(), names
        );
        clippy_utils::diagnostics::span_lint_and_help(
            cx, LINEFAULT_PACKED_ATOMIC, item_span, msg, None,
            "Remove `#[repr(packed)]` from this type, or move the concurrency primitive field(s) into a separate, non-packed wrapper.".to_string()
        );
    }
}

fn analyze_variant<'tcx>(
    cx: &rustc_lint::LateContext<'tcx>,
    item_span: Span,
    variant_label: Option<String>,
    variant_data: &rustc_hir::VariantData<'tcx>,
    layout: rustc_middle::ty::layout::TyAndLayout<'tcx>,
    dummy_args: ty::GenericArgsRef<'tcx>,
    has_generics: bool,
    type_confidence_msg: String,
    cache_line_size: u64,
    struct_align: u64,
    max_nesting_depth: usize,
) -> (bool, Vec<(usize, String, u64, Span, bool)>) {
    let get_confidence_msg = |d1: bool, d2: bool| -> (String, String) {
        let type_confidence = if has_generics && (d1 || d2) {
            type_confidence_msg.clone()
        } else {
            "[Type Confidence: High]".to_string()
        };
        let align_confidence = if struct_align >= cache_line_size {
            "[Alignment: Confirmed]".to_string()
        } else {
            "[Alignment: Unconfirmed]".to_string()
        };
        (type_confidence, align_confidence)
    };

    let prefixed = |raw: &str| -> String {
        match &variant_label {
            Some(v) => format!("{}::{}", v, raw),
            None => raw.to_string(),
        }
    };

    use rustc_middle::ty::TypeVisitableExt;
    let mut primitives: Vec<(usize, String, u64, Span, bool)> = Vec::new();
    let mut all_fields: Vec<(usize, String, u64, Span, bool)> = Vec::new();
    let mut visited: std::collections::HashSet<rustc_span::def_id::DefId> = std::collections::HashSet::new();
    let mut hit_nesting_limit = false;

    for (idx, field_def) in variant_data.fields().iter().enumerate() {
        let field_ty_unsubst = cx.tcx.type_of(field_def.def_id).instantiate_identity();
        let depends_on_t = field_ty_unsubst.has_param();
        let field_ty = cx.tcx.type_of(field_def.def_id).instantiate(cx.tcx, dummy_args);
        let offset = layout.fields.offset(idx).bytes();
        let name = prefixed(&field_def.ident.name.to_string());

        // v0.6.0 (F4 — fixpoint/idempotency): a field that is itself cache-line SIZED and ALIGNED
        // (e.g. `crossbeam_utils::CachePadded<_>`, or a `#[repr(align(64))]` wrapper) occupies whole
        // cache line(s) on its own, so it cannot false-share with any sibling. Excluding it from the
        // concurrent-primitive set is what lets the padding fix converge: after a hot field is
        // wrapped in `CachePadded`, the struct drops below 2 co-located primitives and LF200/202/203
        // go quiet — instead of re-flagging the already-fixed code forever. Verified via
        // autofix_testbed `fixed::` + `negatives::already_padded` (both must be silent).
        let field_isolated = cx.layout_of(field_ty).map_or(false, |l| {
            l.align.abi.bytes() >= cache_line_size && l.size.bytes() >= cache_line_size
        });

        if !field_isolated
            && !field_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized())
        {
            let inner_prims = get_primitives_recursive(
                cx, field_ty, offset, name.clone(), field_def.span, depends_on_t, &mut visited, 1, max_nesting_depth, &mut hit_nesting_limit
            );
            for mut prim in inner_prims {
                prim.0 = idx;
                primitives.push(prim);
            }
        }

        all_fields.push((idx, name.clone(), offset, field_def.span, depends_on_t));

        if let ty::Array(inner_ty, len_const) = field_ty.kind() {
            if !inner_ty.is_freeze(cx.tcx, rustc_middle::ty::TypingEnv::fully_monomorphized()) {
                if let Ok(inner_layout) = cx.layout_of(*inner_ty) {
                    let elem_size = inner_layout.size.bytes();
                    let len = len_const.try_to_target_usize(cx.tcx).unwrap_or(0);
                    if len > 1 && elem_size < cache_line_size {
                        let (type_conf, align_conf) = get_confidence_msg(depends_on_t, false);
                        let msg = format!("{} {} Heuristic: Array field `{}` contains concurrent primitives of size {} bytes, which is less than cache line size {} bytes. Adjacent elements will false-share.", type_conf, align_conf, name, elem_size, cache_line_size);
                        clippy_utils::diagnostics::span_lint_and_help(
                            cx, LINEFAULT_ARRAY_SHARDING, field_def.span, msg, None,
                            format!("Wrap the array's element type in a struct with `#[repr(align({}))]`", cache_line_size),
                        );
                    }
                }
            }
        }
    }

    let get_help_msg = |s_align: u64, c_size: u64| -> String {
        if s_align < c_size {
            format!("Struct alignment is {}, which is less than cache line size {}. Pad the clustered field(s) (e.g. `crossbeam_utils::CachePadded<T>`) so each occupies its own cache line; `#[repr(align({}))]` on the struct only separates array elements, not fields within one shared instance.\n      note: struct likely uses repr(Rust); field offsets are compiler-version-specific — add `#[repr(C)]` for a stable layout.", s_align, c_size, c_size)
        } else {
            "Pad the clustered field(s) (e.g. `crossbeam_utils::CachePadded<T>`), or insert manual padding bytes, so each occupies its own cache line".to_string()
        }
    };

    let mut sorted_prims = primitives.iter().collect::<Vec<_>>();
    sorted_prims.sort_by_key(|p| p.2);
    let mut sorted_all = all_fields.iter().collect::<Vec<_>>();
    sorted_all.sort_by_key(|p| p.2);
    let prim_indices: std::collections::HashSet<usize> = primitives.iter().map(|p| p.0).collect();
    let is_aligned = struct_align >= cache_line_size;

    // --- LINEFAULT clustering (unchanged logic from original) ---
    let mut prim_clusters = Vec::new();
    if !sorted_prims.is_empty() {
        if is_aligned {
            let mut buckets: std::collections::HashMap<u64, Vec<_>> = std::collections::HashMap::new();
            for prim in sorted_prims.iter() {
                buckets.entry(prim.2 / cache_line_size).or_default().push(*prim);
            }
            for (_, mut group) in buckets {
                group.sort_by_key(|p| p.2);
                prim_clusters.push(group);
            }
        } else {
            let mut current_cluster = vec![sorted_prims[0]];
            let mut cluster_min_offset = sorted_prims[0].2;
            for i in 1..sorted_prims.len() {
                let prim = sorted_prims[i];
                if prim.2 - cluster_min_offset < cache_line_size {
                    current_cluster.push(prim);
                } else {
                    prim_clusters.push(current_cluster);
                    current_cluster = vec![prim];
                    cluster_min_offset = prim.2;
                }
            }
            prim_clusters.push(current_cluster);
        }
    }

    for group in prim_clusters.iter() {
        if group.len() > 1 {
            let mut names = Vec::new();
            let mut offsets = Vec::new();
            let mut has_depends_on_t = false;
            let mut is_reordered = false;
            for w in group.windows(2) {
                if w[0].0 > w[1].0 {
                    is_reordered = true;
                }
            }
            for prim in group.iter() {
                names.push(format!("`{}`", prim.1));
                offsets.push(prim.2.to_string());
                if prim.4 {
                    has_depends_on_t = true;
                }
            }
            let (type_conf, align_conf) = get_confidence_msg(has_depends_on_t, false);
            let mut msg = format!("{} {} Heuristic: concurrent primitives {} are clustered (span < {} bytes, offsets {}). This is a structural heuristic and not a guaranteed false-sharing issue.", type_conf, align_conf, names.join(", "), cache_line_size, offsets.join(", "));
            if is_reordered {
                msg.push_str("\n      note: repr(Rust) reordered fields from declaration order.");
            }
            clippy_utils::diagnostics::span_lint_and_help(cx, LINEFAULT, item_span, msg, None, get_help_msg(struct_align, cache_line_size));
        }
    }

    // --- LINEFAULT_GUARDED_DATA (unchanged logic from original) ---
    let mut all_clusters = Vec::new();
    if !sorted_all.is_empty() {
        if is_aligned {
            let mut buckets: std::collections::HashMap<u64, Vec<_>> = std::collections::HashMap::new();
            for field in sorted_all.iter() {
                buckets.entry(field.2 / cache_line_size).or_default().push(*field);
            }
            for (_, mut group) in buckets {
                group.sort_by_key(|p| p.2);
                all_clusters.push(group);
            }
        } else {
            let mut current_cluster = vec![sorted_all[0]];
            let mut cluster_min_offset = sorted_all[0].2;
            for i in 1..sorted_all.len() {
                let field = sorted_all[i];
                if field.2 - cluster_min_offset < cache_line_size {
                    current_cluster.push(field);
                } else {
                    all_clusters.push(current_cluster);
                    current_cluster = vec![field];
                    cluster_min_offset = field.2;
                }
            }
            all_clusters.push(current_cluster);
        }
    }

    for all_group in all_clusters.iter() {
        let mut prims_in_line = Vec::new();
        let mut non_prims_in_line = Vec::new();
        for field in all_group.iter() {
            if prim_indices.contains(&field.0) {
                prims_in_line.push(*field);
            } else {
                non_prims_in_line.push(*field);
            }
        }
        if !prims_in_line.is_empty() && !non_prims_in_line.is_empty() {
            let mut names = Vec::new();
            let mut offsets = Vec::new();
            let mut has_depends_on_t = false;
            let mut is_reordered = false;
            for w in all_group.windows(2) {
                if w[0].0 > w[1].0 {
                    is_reordered = true;
                }
            }
            for field in all_group.iter() {
                let kind = if prim_indices.contains(&field.0) { "(lock)" } else { "(data)" };
                names.push(format!("`{}` {}", field.1, kind));
                offsets.push(field.2.to_string());
                if field.4 {
                    has_depends_on_t = true;
                }
            }
            let (type_conf, align_conf) = get_confidence_msg(has_depends_on_t, false);
            let mut msg = format!("{} {} Heuristic: primitives and data fields {} share a cache line span (< {} bytes, offsets {}). This is the guarded_data variant.", type_conf, align_conf, names.join(", "), cache_line_size, offsets.join(", "));
            if is_reordered {
                msg.push_str("\n      note: repr(Rust) reordered fields from declaration order.");
            }
            clippy_utils::diagnostics::span_lint_and_help(cx, LINEFAULT_GUARDED_DATA, item_span, msg, None, get_help_msg(struct_align, cache_line_size));
        }
        
        // The hit_nesting_limit is now passed to the caller via hit_nesting_limit bool.
        // It's also returned by analyze_variant so we can store it in StructRiskInfo.
    }
    (hit_nesting_limit, primitives)
}

impl<'tcx> LateLintPass<'tcx> for Linefault {
    fn check_body(&mut self, cx: &rustc_lint::LateContext<'tcx>, body: &rustc_hir::Body<'tcx>) {
        let tcx = cx.tcx;
        let def_id = body.id().hir_id.owner.def_id;
        
        if !tcx.is_mir_available(def_id.to_def_id()) {
            return;
        }

        // Only analyze functions and closures to avoid optimized_mir ICEs on constants/statics
        let def_kind = tcx.def_kind(def_id);
        if !matches!(def_kind, rustc_hir::def::DefKind::Fn | rustc_hir::def::DefKind::AssocFn | rustc_hir::def::DefKind::Closure) {
            return;
        }

        let mir_body = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            tcx.optimized_mir(def_id.to_def_id())
        })) {
            Ok(b) => b,
            Err(_) => return,
        };

        for (_bb, bb_data) in mir_body.basic_blocks.iter_enumerated() {
            let terminator = bb_data.terminator();
            if let rustc_middle::mir::TerminatorKind::Call { func, args, fn_span, .. } = &terminator.kind {
                let fn_ty = func.ty(mir_body, tcx);
                if let ty::FnDef(fn_def_id, generic_args) = fn_ty.kind() {
                    
                    // 1. Arc::clone detection
                    if mir_usage::is_arc_clone(tcx, *fn_def_id, generic_args) {
                        if let Some(t) = generic_args.get(0).and_then(|a| a.as_type()) {
                            let inner_ty = utils::peel_transparent_wrappers(tcx, t, 0, self.max_nesting_depth);
                            if let ty::Adt(adt_def, _) = inner_ty.kind() {
                                let struct_def_id = adt_def.did();
                                self.confirmed_types.entry(struct_def_id).or_default().clone_site = Some(*fn_span);
                            }
                        }
                    }

                    // 2. thread::spawn (Tokio/Rayon static spawn)
                    if mir_usage::is_thread_spawn(tcx, *fn_def_id) {
                        if let Some(closure_arg) = args.first() {
                            let closure_ty = closure_arg.node.ty(mir_body, tcx);
                            
                            if let ty::Closure(_, closure_args) = closure_ty.kind() {
                                let upvars = closure_args.as_closure().upvar_tys();
                                for upvar_ty in upvars {
                                    let inner_ty = utils::peel_transparent_wrappers(tcx, upvar_ty, 0, self.max_nesting_depth);
                                    if let ty::Adt(adt_def, _) = inner_ty.kind() {
                                        self.confirmed_types.entry(adt_def.did()).or_default().spawn_site = Some(*fn_span);
                                    }
                                }
                            } else if let ty::Coroutine(_, coroutine_args) = closure_ty.kind() {
                                let upvars = coroutine_args.as_coroutine().upvar_tys();
                                for upvar_ty in upvars {
                                    let inner_ty = utils::peel_transparent_wrappers(tcx, upvar_ty, 0, self.max_nesting_depth);
                                    if let ty::Adt(adt_def, _) = inner_ty.kind() {
                                        self.confirmed_types.entry(adt_def.did()).or_default().spawn_site = Some(*fn_span);
                                    }
                                }
                            }
                        }
                    }

                    // 3. Scoped thread spawn
                    if mir_usage::is_scoped_spawn(tcx, *fn_def_id) {
                        if let Some(closure_arg) = args.get(1).or_else(|| args.first()) {
                            let closure_ty = closure_arg.node.ty(mir_body, tcx);
                            if let ty::Closure(closure_def_id, closure_args) = closure_ty.kind() {
                                let upvars = closure_args.as_closure().upvar_tys();
                                for upvar_ty in upvars {
                                    let mut inner_ty = upvar_ty;
                                    if let ty::Ref(_, peeled, _) = inner_ty.kind() {
                                        inner_ty = *peeled;
                                    }
                                    if let ty::Adt(adt_def, args) = inner_ty.kind() {
                                        let path = tcx.def_path_str(adt_def.did());
                                        if path.contains("Mutex") || path.contains("RwLock") {
                                            if let Some(t) = args.get(0).and_then(|a| a.as_type()) {
                                                inner_ty = t;
                                            }
                                        }
                                    }
                                    if let ty::Adt(adt_def, _) = inner_ty.kind() {
                                        self.confirmed_types.entry(adt_def.did()).or_default().scoped_ref_site = Some(*fn_span);
                                    }
                                }

                                // v0.5.4: RFC 2229 disjoint field captures. When the scoped closure
                                // touches individual fields (`shared.reads.fetch_add(..)`) instead of
                                // the whole struct (a method call on `&shared`), the upvar above is the
                                // FIELD type (`&AtomicU64`) — never a `risky_structs` key — so the loop
                                // above misses the owning struct and LF203 silently falls through to
                                // LF200. The capture PLACE still roots at the parent local, so its
                                // `base_ty` names the owning struct regardless of projection. Register
                                // that. (Harmless for whole-struct captures: `base_ty` == the struct,
                                // already handled above; recording an extra non-risky base is a no-op
                                // since emission only consults `risky_structs`.) See
                                // `plan/spike_lf203_disjoint_capture.md`.
                                if let Some(local_closure_id) = closure_def_id.as_local() {
                                    for cap in tcx.closure_captures(local_closure_id) {
                                        let mut base_ty = cap.place.base_ty;
                                        if let ty::Ref(_, peeled, _) = base_ty.kind() {
                                            base_ty = *peeled;
                                        }
                                        if let ty::Adt(adt_def, _) = base_ty.kind() {
                                            self.confirmed_types.entry(adt_def.did()).or_default().scoped_ref_site = Some(*fn_span);
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // 4. Channel send
                    if mir_usage::is_channel_send(tcx, *fn_def_id) {
                        if let Some(t) = generic_args.get(0).and_then(|a| a.as_type()) {
                            let inner_ty = utils::peel_transparent_wrappers(tcx, t, 0, self.max_nesting_depth);
                            if let ty::Adt(adt_def, _) = inner_ty.kind() {
                                self.confirmed_types.entry(adt_def.did()).or_default().channel_send_site = Some(*fn_span);
                            }
                        }
                    }

                    // 5. thread_local! suppression
                    if mir_usage::is_thread_local_with(tcx, *fn_def_id) {
                        if let Some(t) = generic_args.get(0).and_then(|a| a.as_type()) {
                            let inner_ty = utils::peel_transparent_wrappers(tcx, t, 0, self.max_nesting_depth);
                            if let ty::Adt(adt_def, _) = inner_ty.kind() {
                                self.thread_local_types.insert(adt_def.did());
                            }
                        }
                    }
                }
            }
        }
    }

    fn check_item(&mut self, cx: &rustc_lint::LateContext<'tcx>, item: &'tcx rustc_hir::Item<'tcx>) {
        let hir_generics = match &item.kind {
            rustc_hir::ItemKind::Struct(_, g, _) => g,
            rustc_hir::ItemKind::Enum(_, g, _) => g,
            _ => return,
        };

        let def_id = item.owner_id.to_def_id();

        let mut has_generics = false;
        for _ in hir_generics.params {
            has_generics = true;
        }

        let arch_str = cx.tcx.sess.target.arch.to_string();
        let cache_line_size = get_cache_line_size(&arch_str);

        let should_skip_struct = std::rc::Rc::new(std::cell::Cell::new(false));
        let has_const_generic_estimate = std::rc::Rc::new(std::cell::Cell::new(false));

        let mut type_confidence_msg = "[Type Confidence: Estimate (T substituted)]".to_string();

        let dummy_args = ty::GenericArgs::for_item(cx.tcx, def_id, |param, _| match param.kind {
            ty::GenericParamDefKind::Type { .. } => {
                let size;
                let mut is_copy = false;
                let mut is_send_sync = false;
                
                let predicates = cx.tcx.predicates_of(def_id);
                for (predicate, _) in predicates.predicates {
                    if let Some(trait_ref) = predicate.as_trait_clause() {
                        let trait_def_id = trait_ref.def_id();
                        let path = cx.tcx.def_path_str(trait_def_id);
                        if path.ends_with("::Copy") { is_copy = true; }
                        if path.ends_with("::Send") || path.ends_with("::Sync") { is_send_sync = true; }
                    }
                }
                
                if is_copy {
                    size = 8;
                    type_confidence_msg = "[Type Confidence: EstimateCopyBound]".to_string();
                } else if is_send_sync {
                    size = 128;
                    type_confidence_msg = "[Type Confidence: EstimateSendSync]".to_string();
                } else {
                    size = 128;
                    type_confidence_msg = "[Type Confidence: EstimateUnbounded]".to_string();
                }
                
                ty::Ty::new_array(cx.tcx, cx.tcx.types.u8, size).into()
            }
            ty::GenericParamDefKind::Lifetime => cx.tcx.lifetimes.re_erased.into(),
            ty::GenericParamDefKind::Const { has_default: _, .. } => {
                let const_ty = cx.tcx.type_of(param.def_id).instantiate_identity();
                if const_ty.is_bool() {
                    return ty::Const::from_bool(cx.tcx, false).into();
                }
                if !const_ty.is_integral() {
                    should_skip_struct.set(true);
                    return ty::Const::from_target_usize(cx.tcx, 0).into();
                }

                let mut is_padding = false;
                let adt_def = cx.tcx.adt_def(def_id);
                for (_i, field) in adt_def.all_fields().enumerate() {
                        let field_ty = cx.tcx.type_of(field.did).instantiate_identity();
                        let mut references_param = false;
                        for arg in field_ty.walk() {
                            if let Some(c) = arg.as_const() {
                                if let rustc_middle::ty::ConstKind::Param(p) = c.kind() {
                                    if p.index == param.index {
                                        references_param = true;
                                        break;
                                    }
                                }
                            }
                        }
                        if references_param {
                            let item_name = cx.tcx.item_name(field.did);
                            let field_name = item_name.as_str();
                            if field_name.contains("pad") || field_name.contains("align") {
                                is_padding = true;
                                break;
                            }
                        }
                    }

                let size = if is_padding { 128 } else { 2 };
                has_const_generic_estimate.set(true);
                ty::Const::from_target_usize(cx.tcx, size as u64).into()
            }
        });

        if should_skip_struct.get() {
            return;
        }

        let ty = cx.tcx.type_of(def_id).instantiate(cx.tcx, dummy_args);

        check_packed_atomic(cx, item.span, def_id, ty, dummy_args);

        let definitely_not_sync = if adt_has_sync_rescue(cx.tcx, def_id) {
            false
        } else if let rustc_middle::ty::Adt(def, args) = ty.kind() {
            def.all_fields().any(|f| field_is_definitely_not_sync(cx.tcx, f.ty(cx.tcx, args)))
        } else {
            false
        };
        if definitely_not_sync {
            return;
        }

        let full_layout = match cx.layout_of(ty) {
            Ok(l) => l,
            Err(_) => return,
        };
        let struct_align = full_layout.align.abi.bytes();

        match &item.kind {
            rustc_hir::ItemKind::Struct(_, _, variant_data) => {
                let (hit_nesting_limit, primitives) = analyze_variant(
                    cx, item.span, None, variant_data, full_layout,
                    dummy_args, has_generics, type_confidence_msg.clone(), cache_line_size, struct_align, self.max_nesting_depth,
                );

                // ============================================================
                // LF200/LF201: Usage-aware false sharing (v0.3.0 Phase 1)
                // ============================================================


                let sharing = mir_usage::detect_sharing_evidence(cx, def_id);

                // Phase 2 (v0.4.1): Classify each field's concurrency type
                let mut field_classes = std::collections::HashMap::new();
                for (idx, field_def) in variant_data.fields().iter().enumerate() {
                    let field_ty = cx.tcx.type_of(field_def.def_id).instantiate(cx.tcx, dummy_args);
                    field_classes.insert(idx, mir_usage::classify_field_type(cx.tcx, field_ty));
                }

                let struct_name = cx.tcx.def_path_str(def_id);

                // Asli concurrency-primitive fields — NeverShareable (Cell/RefCell/Rc/OnceCell)
                // ko chhod ke, kyunki ve kabhi cross-thread share ho hi nahi sakte.
                // v0.6.1 (Cause B): BlockingSync (Mutex/RwLock/Condvar) bhi chhod do — LineFault
                // ka scope lock-free false sharing hai; lock word koi hammered atomic nahi.
                let valid_primitives: Vec<_> = primitives.iter().filter(|p| {
                    !matches!(field_classes.get(&p.0),
                        Some(mir_usage::ConcurrencyClass::NeverShareable)
                        | Some(mir_usage::ConcurrencyClass::BlockingSync))
                }).collect();

                // Bug 1 fix: "co-located" hone ke liye kam se kam 2 GENUINE primitives chahiye —
                // Use raw valid_primitives count to avoid parent-collapse false-negatives (like Mega).
                let has_concurrent_fields = valid_primitives.len() >= 2;

                if has_concurrent_fields {
                    // Bug 3 fix: span sirf REAL primitive-fields ki absolute offsets se, poore struct-size se nahi.
                    let concurrent_offsets: Vec<u64> = valid_primitives.iter()
                        .map(|p| p.2)
                        .collect();
                    let span = concurrent_offsets.iter().max().unwrap()
                             - concurrent_offsets.iter().min().unwrap();

                    let structural_score = if span <= cache_line_size / 4 { 100 }
                        else if span <= cache_line_size / 2 { 75 }
                        else if span <= cache_line_size * 3 / 4 { 50 }
                        else { 25 };

                    let total_structural = structural_score + sharing.confidence_bonus();

                    let valid_prim_cloned = valid_primitives.into_iter().cloned().collect();
                    self.risky_structs.entry(def_id).or_default().push(StructRiskInfo {
                        item_span: item.span,
                        struct_name,
                        struct_align,
                        cache_line_size,
                        total_structural,
                        sharing,
                        hit_nesting_limit,
                        has_const_generic: has_const_generic_estimate.get(),
                        valid_primitives: valid_prim_cloned,
                        field_classes: field_classes.clone(),
                        variant_idx: None,
                    });
                }
            }
            rustc_hir::ItemKind::Enum(_, _, enum_def) => {
                for (i, hir_variant) in enum_def.variants.iter().enumerate() {
                    let variant_idx = rustc_abi::VariantIdx::from_usize(i);
                    let variant_layout = full_layout.for_variant(cx, variant_idx);
                    let (hit_nesting_limit, primitives) = analyze_variant(
                        cx, item.span, Some(hir_variant.ident.name.to_string()), &hir_variant.data, variant_layout,
                        dummy_args, has_generics, type_confidence_msg.clone(), cache_line_size, struct_align, self.max_nesting_depth,
                    );

                    // ============================================================
                    // LF200/LF201: Usage-aware false sharing for enum variants
                    // (v0.4.0 — reviewer-identified gap: enum variants were missing
                    //  usage-scoring that struct items already had)
                    // ============================================================

                    let sharing = mir_usage::detect_sharing_evidence(cx, def_id);

                    // Phase 2 (v0.4.1): Classify each field's concurrency type
                    let mut field_classes = std::collections::HashMap::new();
                    for (idx, field_def) in hir_variant.data.fields().iter().enumerate() {
                        let field_ty = cx.tcx.type_of(field_def.def_id).instantiate(cx.tcx, dummy_args);
                        field_classes.insert(idx, mir_usage::classify_field_type(cx.tcx, field_ty));
                    }

                    // Asli concurrency-primitive fields — NeverShareable + BlockingSync (v0.6.1) ko chhod ke.
                    let valid_primitives: Vec<_> = primitives.iter().filter(|p| {
                        !matches!(field_classes.get(&p.0),
                            Some(mir_usage::ConcurrencyClass::NeverShareable)
                            | Some(mir_usage::ConcurrencyClass::BlockingSync))
                    }).collect();

                    let has_concurrent_fields = valid_primitives.len() >= 2;

                    if has_concurrent_fields {
                        // Bug 3 fix: span sirf REAL primitive-fields ki absolute offsets se, poore struct-size se nahi.
                        let concurrent_offsets: Vec<u64> = valid_primitives.iter()
                            .map(|p| p.2)
                            .collect();
                        let span = concurrent_offsets.iter().max().unwrap()
                                 - concurrent_offsets.iter().min().unwrap();

                        // F3 (v0.5.2): pehle yahan ek extra `struct_align >= cache_line_size => 100`
                        // shortcut tha jo struct path (upar) mein nahi. Wo v0.4.3 "alignment decouple"
                        // (aligned-struct ka +100 inflation hataya) ka contradiction tha — enum branch
                        // mein stale reh gaya. Ab struct path jaisa plain span-ladder.
                        let structural_score = if span <= cache_line_size / 4 { 100 }
                            else if span <= cache_line_size / 2 { 75 }
                            else if span <= cache_line_size * 3 / 4 { 50 }
                            else { 25 };

                        let total_structural = structural_score + sharing.confidence_bonus();
                        let variant_name = format!("{}::{}", cx.tcx.def_path_str(def_id), hir_variant.ident.name);

                        // v0.4.6 (I2): har risky variant ko enum ke DefId ke Vec mein push karte
                        // hain — pehle insert() overwrite karta tha, jisse multi-variant enum mein
                        // sirf aakhri variant ki warning aati thi. Ab sabhi variants store hote hain.
                        let valid_prim_cloned = valid_primitives.into_iter().cloned().collect();
                        self.risky_structs.entry(def_id).or_default().push(StructRiskInfo {
                            item_span: hir_variant.span,
                            struct_name: variant_name,
                            struct_align,
                            cache_line_size,
                            total_structural,
                            sharing,
                            hit_nesting_limit,
                            has_const_generic: has_const_generic_estimate.get(),
                            valid_primitives: valid_prim_cloned,
                            field_classes: field_classes.clone(),
                            variant_idx: Some(variant_idx.as_u32()),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn check_expr(&mut self, cx: &rustc_lint::LateContext<'tcx>, expr: &'tcx rustc_hir::Expr<'tcx>) {
        let ty = cx.typeck_results().expr_ty_adjusted(expr);
        if let rustc_middle::ty::Adt(def, _) = ty.kind() {
            let outer_def_id = def.did();
            let inner_ty = utils::peel_transparent_wrappers(cx.tcx, ty, 0, self.max_nesting_depth);
            if let rustc_middle::ty::Adt(inner_def, _) = inner_ty.kind() {
                let inner_def_id = inner_def.did();
                if outer_def_id != inner_def_id {
                    self.wrapper_graph.entry(outer_def_id).or_default().insert(inner_def_id);
                }
            }
        }
    }

    fn check_crate_post(&mut self, cx: &rustc_lint::LateContext<'tcx>) {
        let lf_config = config::LinefaultConfig::load();
        let min_confidence_level = lf_config.min_confidence_level();

        let mut struct_trait_methods: std::collections::HashMap<rustc_span::def_id::DefId, Vec<rustc_span::def_id::DefId>> = std::collections::HashMap::new();
        
        for (&_trait_def_id, impls) in cx.tcx.all_local_trait_impls(()).iter() {
            for &impl_local_def_id in impls {
                let impl_def_id = impl_local_def_id.to_def_id();
                let self_ty = cx.tcx.type_of(impl_def_id).instantiate_identity();
                if let rustc_middle::ty::Adt(adt_def, _) = self_ty.kind() {
                    let struct_def_id = adt_def.did();
                    
                    let impl_items = cx.tcx.associated_items(impl_def_id);
                    for item in impl_items.in_definition_order() {
                        if matches!(item.kind, rustc_middle::ty::AssocKind::Fn { .. }) {
                            struct_trait_methods.entry(struct_def_id).or_default().push(item.def_id);
                        }
                    }
                }
            }
        }

        // v0.4.6 (I3): flatten (def_id, info) directly — def_id pehle se haath mein hota hai,
        // to purana O(n²) ptr::eq reverse-lookup (aur uska fragile .unwrap()) khatam ho gaya.
        let mut sorted_risks: Vec<(rustc_span::def_id::DefId, &StructRiskInfo)> = self.risky_structs
            .iter()
            .flat_map(|(&d, v)| v.iter().map(move |info| (d, info)))
            .collect();
        sorted_risks.sort_by_key(|(_, risk)| (risk.item_span.lo(), risk.item_span.hi()));

        for (def_id, info) in sorted_risks {
            let evidence = self.confirmed_types.get(&def_id).cloned().unwrap_or_default();
            
            let mut methods_to_analyze = Vec::new();
            
            // 1. Inherent methods
            for &impl_def_id in cx.tcx.inherent_impls(def_id) {
                for item in cx.tcx.associated_items(impl_def_id).in_definition_order() {
                    if matches!(item.kind, rustc_middle::ty::AssocKind::Fn { .. }) {
                        methods_to_analyze.push(item.def_id);
                    }
                }
            }
            // 2. Trait methods
            if let Some(tm) = struct_trait_methods.get(&def_id) {
                methods_to_analyze.extend(tm.iter().copied());
            }
            
            // 3. Wrapper methods (Outer -> Inner)
            for (&outer_id, inner_ids) in self.wrapper_graph.iter() {
                if inner_ids.contains(&def_id) {
                    for &impl_def_id in cx.tcx.inherent_impls(outer_id) {
                        for item in cx.tcx.associated_items(impl_def_id).in_definition_order() {
                            if matches!(item.kind, rustc_middle::ty::AssocKind::Fn { .. }) {
                                methods_to_analyze.push(item.def_id);
                            }
                        }
                    }
                    if let Some(tm) = struct_trait_methods.get(&outer_id) {
                        methods_to_analyze.extend(tm.iter().copied());
                    }
                }
            }
            
            // Deduplicate methods just in case
            methods_to_analyze.sort_by_key(|id| id.index);
            methods_to_analyze.dedup();
            
            // Now call mir_usage
            let usage_report = mir_usage::analyze_struct_usage_from_methods(cx, def_id, &methods_to_analyze);
            let field_indices: Vec<usize> = info.valid_primitives.iter().map(|p| p.0).collect();
            let usage_score = mir_usage::compute_usage_score(&usage_report, &field_indices, &info.field_classes, info.variant_idx);
            
            let has_init_once = info.field_classes.values().any(|c| matches!(c, mir_usage::ConcurrencyClass::InitOnceSync));
            let (confidence, raw_score) = mir_usage::compute_confidence(info.total_structural, usage_score, has_init_once);

            let method_count = usage_report.methods_analyzed.len();
            let total_accesses: u32 = usage_report.field_stats.values()
                .map(|s| s.direct_reads + s.direct_writes)
                .sum();
            let loop_methods: usize = usage_report.field_stats.values()
                .filter(|s| s.loop_body_hits > 0)
                .count();

            // v0.6.0 (F1/F2): correct remedy for the *intra-struct* false sharing these lints
            // detect is per-field padding, NOT `#[repr(align)]` on the whole struct (which
            // leaves the two fields' relative offsets — and the false sharing — unchanged;
            // see plan/findings_v0.6.0_autofix_review.md). Anchor a `CachePadded<T>` wrap on
            // the lowest-offset hot field so it shifts the rest of the cluster off the line.
            // Emitted as MaybeIncorrect (review-only): rewriting the field type also requires
            // updating construction sites + adding `crossbeam-utils`, so it must never be
            // auto-applied by `cargo fix`. Exactly one lint branch below fires per `info`, and
            // each borrows these immutably, so a single computation is shared safely.
            let cache_padded = info.valid_primitives.iter()
                .min_by_key(|p| p.2)
                .map(|p| p.0)
                .and_then(|field_idx| utils::cache_padded_fix(cx, def_id, field_idx));
            let hot_field_names: String = {
                let mut names: Vec<&str> = info.valid_primitives.iter()
                    .map(|p| p.1.as_str()).collect();
                names.dedup();
                names.join(", ")
            };

            if evidence.clone_site.is_some() && evidence.spawn_site.is_some() {
                let msg = format!("[LF202] confirmed cross-thread false sharing risk in `{}`", info.struct_name);
                clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF202, info.item_span, msg, |diag| {
                    diag.span_note(evidence.clone_site.unwrap(), "cloned into an `Arc` here");
                    diag.span_note(evidence.spawn_site.unwrap(), "and moved into a spawned thread here");
                    diag.help(format!("fields share a cache line and are accessed from different threads — pad the hot field(s) (e.g. `CachePadded`); `#[repr(align({}))]` on the struct only separates array elements, not fields within one shared instance", info.cache_line_size));
                    if let Some(f) = &cache_padded {
                        diag.span_suggestion(f.ty_span, format!("wrap `{}` in `CachePadded` to give it its own cache line", f.field_name), f.replacement.clone(), rustc_errors::Applicability::MaybeIncorrect);
                        diag.note(format!("hot fields sharing the line: {}", hot_field_names));
                        diag.note("review-only: also change each construction site to `CachePadded::new(...)` and add `crossbeam-utils` to Cargo.toml");
                    }
                    diag.note(format!("[Thread-Sharing: Confirmed (Arc + spawn)] [Confidence: {}]", confidence));
                    diag.note(format!("confidence raw={:.1}, structural={}, usage={}", raw_score, info.total_structural, usage_score));
                    if info.hit_nesting_limit {
                        diag.note("Analysis truncated at maximum nesting depth. Deeper structures were not analyzed.");
                    }
                });
            } else if let Some(channel_span) = evidence.channel_send_site {
                let msg = format!("[LF202] confirmed cross-thread false sharing risk in `{}`", info.struct_name);
                clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF202, info.item_span, msg, |diag| {
                    diag.span_note(channel_span, "sent across a thread boundary via channel here");
                    diag.help(format!("fields share a cache line and are accessed from different threads — pad the hot field(s) (e.g. `CachePadded`); `#[repr(align({}))]` on the struct only separates array elements, not fields within one shared instance", info.cache_line_size));
                    if let Some(f) = &cache_padded {
                        diag.span_suggestion(f.ty_span, format!("wrap `{}` in `CachePadded` to give it its own cache line", f.field_name), f.replacement.clone(), rustc_errors::Applicability::MaybeIncorrect);
                        diag.note(format!("hot fields sharing the line: {}", hot_field_names));
                        diag.note("review-only: also change each construction site to `CachePadded::new(...)` and add `crossbeam-utils` to Cargo.toml");
                    }
                    diag.note(format!("[Thread-Sharing: Confirmed (channel send)] [Confidence: {}]", confidence));
                    diag.note(format!("confidence raw={:.1}, structural={}, usage={}", raw_score, info.total_structural, usage_score));
                    if info.hit_nesting_limit {
                        diag.note("Analysis truncated at maximum nesting depth. Deeper structures were not analyzed.");
                    }
                });
            } else if let Some(scoped_span) = evidence.scoped_ref_site {
                let msg = format!("[LF203] confirmed cross-thread false sharing risk in `{}`", info.struct_name);
                clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF203, info.item_span, msg, |diag| {
                    diag.span_note(scoped_span, "captured by reference in a scoped thread here");
                    diag.help(format!("fields share a cache line and are accessed from different threads — pad the hot field(s) (e.g. `CachePadded`); `#[repr(align({}))]` on the struct only separates array elements, not fields within one shared instance", info.cache_line_size));
                    if let Some(f) = &cache_padded {
                        diag.span_suggestion(f.ty_span, format!("wrap `{}` in `CachePadded` to give it its own cache line", f.field_name), f.replacement.clone(), rustc_errors::Applicability::MaybeIncorrect);
                        diag.note(format!("hot fields sharing the line: {}", hot_field_names));
                        diag.note("review-only: also change each construction site to `CachePadded::new(...)` and add `crossbeam-utils` to Cargo.toml");
                    }
                    diag.note(format!("[Thread-Sharing: Confirmed (scoped reference capture)] [Confidence: {}]", confidence));
                    diag.note(format!("confidence raw={:.1}, structural={}, usage={}", raw_score, info.total_structural, usage_score));
                    if info.hit_nesting_limit {
                        diag.note("Analysis truncated at maximum nesting depth. Deeper structures were not analyzed.");
                    }
                });
            } else {
                if self.thread_local_types.contains(&def_id) {
                    let msg = format!("[LF201] low-confidence structural false sharing hint for `{}`", info.struct_name);
                    clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF201, info.item_span, msg, |diag| {
                        diag.note("Struct appears to be used via thread_local! — false sharing unlikely.");
                        diag.note("Known Limitation: Suppression is type-wide, not site-specific. If this type is also used outside thread_local! elsewhere, that usage won't be separately flagged.");
                    });
                } else if usage_score == 0 && !info.has_const_generic {
                    // v0.6.2 (Cause A / D2-a, D3 — usage-gated LF200): a plain struct with ZERO
                    // observed intra-crate access, and no confirmed cross-thread evidence (LF202/203
                    // are handled above), is structural-only risk. Under the v0.4.1 "uncapped
                    // severity" design such a struct scored HIGH/VERY_HIGH and fired LF200 — an
                    // overclaim, since the *usage-aware* lint had no usage. Demote it to the
                    // low-confidence LF201 hint so it is honestly labeled. This replaces the old
                    // dead `usage_score == 0` suppression that sat *behind* the confidence gate and
                    // was unreachable under the default `min_confidence = LOW` (see
                    // plan/findings_lf200_falsepositive_rootcause.md §2b). Const-generic estimates
                    // (LF204) are structural by nature and stay exempt — handled below.
                    let msg = format!(
                        "[LF201] [Structural-only] fields in `{}` are co-located but had ZERO \
                         observed intra-crate access — structural false-sharing hint (LF200 \
                         requires an observed usage signal)",
                        info.struct_name,
                    );
                    clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF201, info.item_span, msg, |diag| {
                        diag.note(format!(
                            "structural={}, usage=0 (raw={:.1}, sharing={:?}); reported as \
                             low-confidence LF201, not LF200, because no intra-crate access was observed",
                            info.total_structural, raw_score, info.sharing,
                        ));
                        diag.note("Note: usage score reflects intra-crate impl methods only. If this type is hot in downstream crates, its usage is invisible here — review manually.");
                        if info.hit_nesting_limit {
                            diag.note("Analysis truncated at maximum nesting depth. Deeper structures were not analyzed.");
                        }
                    });
                } else if confidence >= min_confidence_level {
                    if info.has_const_generic {
                        let msg = format!(
                            "[LF204] [{}] [Const Generic Estimate] fields in `{}` may suffer from false sharing",
                            confidence,
                            info.struct_name
                        );
                        clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF204, info.item_span, msg, |diag| {
                            diag.note(format!(
                                "confidence raw={:.1}, structural={}, usage={}, sharing={:?}",
                                raw_score, info.total_structural, usage_score, info.sharing
                            ));
                            diag.note("Note: usage score reflects intra-crate impl methods only. Downstream usage patterns are not visible to this analysis.");
                            if has_init_once {
                                diag.note("Field is OnceLock — write-once/read-many pattern; real contention window is minimal.");
                            }
                            if info.hit_nesting_limit {
                                diag.note("Analysis truncated at maximum nesting depth. Deeper structures were not analyzed.");
                            }
                        });
                    } else {
                        let msg = format!(
                            "[LF200] [{}] [Alignment: {}] fields in `{}` are co-located \
                             AND accessed {} times across {} impl methods ({} in loops)",
                            confidence,
                            if info.struct_align >= info.cache_line_size { "Confirmed" } else { "Unconfirmed" },
                            info.struct_name,
                            total_accesses,
                            method_count,
                            loop_methods,
                        );
                        clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF200, info.item_span, msg, |diag| {
                            if let Some(f) = &cache_padded {
                                diag.help(format!("pad the hot field(s) (e.g. `CachePadded`); `#[repr(align({}))]` on the struct only separates array elements, not fields within one shared instance", info.cache_line_size));
                                diag.span_suggestion(f.ty_span, format!("wrap `{}` in `CachePadded` to give it its own cache line", f.field_name), f.replacement.clone(), rustc_errors::Applicability::MaybeIncorrect);
                                diag.note(format!("hot fields sharing the line: {}", hot_field_names));
                                diag.note("review-only: also change each construction site to `CachePadded::new(...)` and add `crossbeam-utils` to Cargo.toml");
                            }
                            diag.note(format!(
                                "confidence raw={:.1}, structural={}, usage={}, sharing={:?}",
                                raw_score, info.total_structural, usage_score, info.sharing
                            ));
                            diag.note("Note: usage score reflects intra-crate impl methods only. Downstream usage patterns are not visible to this analysis.");
                            if has_init_once {
                                diag.note("Field is OnceLock — write-once/read-many pattern; real contention window is minimal.");
                            }
                            if info.hit_nesting_limit {
                                diag.note("Analysis truncated at maximum nesting depth. Deeper structures were not analyzed.");
                            }
                        });
                    }
                } else {
                    // usage_score > 0 here (zero-usage is demoted to LF201 above), but confidence
                    // is below min_confidence_level → low-confidence structural hint.
                    let msg = format!(
                        "[LF201] [{}] Structural false sharing hint for `{}` (usage_score={}, sharing={:?})",
                        confidence, info.struct_name, usage_score, info.sharing,
                    );
                    clippy_utils::diagnostics::span_lint_and_then(cx, LINEFAULT_LF201, info.item_span, msg, |diag| {
                        diag.note("Note: usage score reflects intra-crate impl methods only. Downstream usage patterns are not visible to this analysis.");
                        if info.hit_nesting_limit {
                            diag.note("Analysis truncated at maximum nesting depth. Deeper structures were not analyzed.");
                        }
                    });
                }
            }
        }
    }
}

#[test]
fn ui() {
    dylint_testing::ui_test(env!("CARGO_PKG_NAME"), "tests/ui");
}

